part of 'device_rack_controls.dart';

final Map<String, DateTime> _lastEnumTapByKey = <String, DateTime>{};
final Map<String, DateTime> _lastBoolTapByParam = <String, DateTime>{};

/// Tag pill selector rendered on a device card for enum parameters (`M13.3`).
class DeviceCardEnumTagPills extends StatelessWidget {
  const DeviceCardEnumTagPills({
    required this.paramName,
    required this.enumTags,
    required this.value,
    required this.accentColor,
    required this.onChanged,
    this.displayLabel,
    super.key,
  });

  final String paramName;
  final String? displayLabel;
  final List<String> enumTags;
  final double value;
  final Color accentColor;
  final ValueChanged<double> onChanged;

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
            (isLightMode && accentColor.computeLuminance() > 0.25)
                ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.52)!
                : accentColor;
        final selectedIndex =
            enumTags.isEmpty
                ? 0
                : (value.isFinite
                    ? value.round().clamp(0, enumTags.length - 1)
                    : 0);
        final maxTags = math.min(4, enumTags.length);
        final visibleIndices = <int>[
          for (int i = 0; i < maxTags; i++)
            (i == maxTags - 1 && selectedIndex >= maxTags) ? selectedIndex : i,
        ];
        return KeyedSubtree(
          key: Key('knob_$paramName'),
          child: Container(
            key: Key('device_param_enum_$paramName'),
            padding: const EdgeInsets.symmetric(horizontal: 4.0, vertical: 2.0),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              mainAxisAlignment: MainAxisAlignment.center,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: () => onChanged(0.0),
                  child: Container(
                    key: Key('device_param_enum_label_badge_$paramName'),
                    height: 14.0,
                    padding: const EdgeInsets.symmetric(horizontal: 4.5),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        displayLabel ?? formatDeviceParamLabel(paramName),
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w600,
                          color: studioTheme.secondaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
                const SizedBox(height: 2.0),
                Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    for (
                      int idx = 0;
                      idx < visibleIndices.length;
                      idx++
                    ) ...<Widget>[
                      if (idx > 0) const SizedBox(width: 2.0),
                      InkWell(
                        key: Key(
                          'device_param_enum_${paramName}_${enumTags[visibleIndices[idx]]}',
                        ),
                        onTap: () {
                          final tapKey = '$paramName:${visibleIndices[idx]}';
                          final now = DateTime.now();
                          final prev = _lastEnumTapByKey[tapKey];
                          if (prev != null &&
                              now.difference(prev) <=
                                  const Duration(milliseconds: 350)) {
                            _lastEnumTapByKey.remove(tapKey);
                            onChanged(0.0);
                            return;
                          }
                          _lastEnumTapByKey[tapKey] = now;
                          onChanged(visibleIndices[idx].toDouble());
                          final denom = math.max(1, enumTags.length - 1);
                          MidiLearnManager.instance.sendFeedbackForTarget(
                            'param:$paramName',
                            (visibleIndices[idx] / denom).clamp(0.0, 1.0),
                          );
                        },
                        borderRadius: BorderRadius.circular(5.0),
                        child: Container(
                          key: Key(
                            'device_param_enum_badge_${paramName}_${enumTags[visibleIndices[idx]]}',
                          ),
                          height: 18.0,
                          padding: const EdgeInsets.symmetric(horizontal: 5.0),
                          decoration: BoxDecoration(
                            color:
                                visibleIndices[idx] == selectedIndex
                                    ? effectiveAccent.withValues(alpha: 0.22)
                                    : studioTheme.interactiveSurface,
                            borderRadius: BorderRadius.circular(5.0),
                            border:
                                visibleIndices[idx] == selectedIndex
                                    ? Border.all(
                                      color: effectiveAccent,
                                      width: 0.8,
                                    )
                                    : null,
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              '#${enumTags[visibleIndices[idx]]}',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight:
                                    visibleIndices[idx] == selectedIndex
                                        ? FontWeight.w700
                                        : FontWeight.w500,
                                color:
                                    visibleIndices[idx] == selectedIndex
                                        ? effectiveAccent
                                        : studioTheme.secondaryText,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                              ),
                            ),
                          ),
                        ),
                      ),
                    ],
                  ],
                ),
              ],
            ),
          ),
        );
      },
    );
  }
}

/// Boolean switch toggle pill rendered on a device card for switch parameters (`M13.3`).
class DeviceCardBoolToggle extends StatelessWidget {
  const DeviceCardBoolToggle({
    required this.paramName,
    required this.value,
    required this.accentColor,
    required this.onChanged,
    this.displayLabel,
    super.key,
  });

  final String paramName;
  final String? displayLabel;
  final double value;
  final Color accentColor;
  final ValueChanged<double> onChanged;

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
            (isLightMode && accentColor.computeLuminance() > 0.25)
                ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.52)!
                : accentColor;
        final isOn = value >= 0.5;
        return KeyedSubtree(
          key: Key('knob_$paramName'),
          child: InkWell(
            key: Key('device_param_bool_$paramName'),
            onTap: () {
              final now = DateTime.now();
              final prev = _lastBoolTapByParam[paramName];
              if (prev != null &&
                  now.difference(prev) <= const Duration(milliseconds: 350)) {
                _lastBoolTapByParam.remove(paramName);
                onChanged(0.0);
                return;
              }
              _lastBoolTapByParam[paramName] = now;
              final nextVal = isOn ? 0.0 : 1.0;
              onChanged(nextVal);
              MidiLearnManager.instance.sendFeedbackForTarget(
                'param:$paramName',
                nextVal,
              );
            },
            borderRadius: BorderRadius.circular(5.0),
            child: Padding(
              padding: const EdgeInsets.symmetric(
                horizontal: 4.0,
                vertical: 2.0,
              ),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                mainAxisAlignment: MainAxisAlignment.center,
                children: <Widget>[
                  GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap: () => onChanged(0.0),
                    child: Container(
                      key: Key('device_param_bool_label_badge_$paramName'),
                      height: 14.0,
                      padding: const EdgeInsets.symmetric(horizontal: 4.5),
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
                          displayLabel ?? formatDeviceParamLabel(paramName),
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w600,
                            color: studioTheme.secondaryText,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(height: 2.0),
                  Container(
                    key: Key('device_param_bool_value_badge_$paramName'),
                    height: 18.0,
                    padding: const EdgeInsets.symmetric(horizontal: 6.0),
                    decoration: BoxDecoration(
                      color:
                          isOn
                              ? effectiveAccent.withValues(alpha: 0.22)
                              : studioTheme.interactiveSurface,
                      borderRadius: BorderRadius.circular(5.0),
                      border:
                          isOn
                              ? Border.all(color: effectiveAccent, width: 0.8)
                              : null,
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        isOn ? 'On' : 'Off',
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w700,
                          color:
                              isOn
                                  ? effectiveAccent
                                  : studioTheme.secondaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}

/// Asset path badge rendered on a device card for `DataType::Asset` port parameters (`M13.3`).
class DeviceCardPathPickerPill extends StatelessWidget {
  const DeviceCardPathPickerPill({
    required this.paramName,
    required this.pathLabel,
    required this.accentColor,
    this.displayLabel,
    this.onTap,
    super.key,
  });

  final String paramName;
  final String? displayLabel;
  final String pathLabel;
  final Color accentColor;
  final VoidCallback? onTap;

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
            (isLightMode && accentColor.computeLuminance() > 0.25)
                ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.52)!
                : accentColor;
        return KeyedSubtree(
          key: Key('knob_$paramName'),
          child: InkWell(
            key: Key('device_param_path_$paramName'),
            onTap: onTap,
            borderRadius: BorderRadius.circular(5.0),
            child: Padding(
              padding: const EdgeInsets.symmetric(
                horizontal: 4.0,
                vertical: 2.0,
              ),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                mainAxisAlignment: MainAxisAlignment.center,
                children: <Widget>[
                  GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap: onTap,
                    child: Container(
                      key: Key('device_param_path_label_badge_$paramName'),
                      height: 14.0,
                      padding: const EdgeInsets.symmetric(horizontal: 4.5),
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
                          displayLabel ?? formatDeviceParamLabel(paramName),
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w600,
                            color: studioTheme.secondaryText,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(height: 2.0),
                  Container(
                    key: Key('device_param_path_value_badge_$paramName'),
                    height: 18.0,
                    padding: const EdgeInsets.symmetric(horizontal: 6.0),
                    decoration: BoxDecoration(
                      color: studioTheme.interactiveSurface,
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        pathLabel.isEmpty ? 'asset' : pathLabel,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w600,
                          color: effectiveAccent,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}

/// TEMBRO Blocks per-card `[Seed]` (deterministic sweet-spot variation) and
/// `[Snap]` (musical grid quantization) micro-action pills.
class DeviceCardMicroActions extends StatefulWidget {
  const DeviceCardMicroActions({
    required this.device,
    required this.accentColor,
    required this.resolveParamValue,
    required this.onParamChanged,
    this.isFrozen = false,
    super.key,
  });

  final DeviceCardData device;
  final Color accentColor;
  final double Function(DeviceCardParam param) resolveParamValue;
  final void Function(DeviceCardParam param, double newValue) onParamChanged;
  final bool isFrozen;

  @override
  State<DeviceCardMicroActions> createState() => _DeviceCardMicroActionsState();
}

class _DeviceCardMicroActionsState extends State<DeviceCardMicroActions> {
  int _seedStep = 0;
  final Map<Key, DateTime> _lastTapTimeByPill = <Key, DateTime>{};

  void _resetAllParams() {
    for (final p in widget.device.params) {
      if (!p.isPath) widget.onParamChanged(p, p.defaultValue);
    }
  }

  static bool _isLogFreqParam(DeviceCardParam p) {
    final uLower = p.unit.toLowerCase().replaceFirst('.', '');
    final lower = p.name.toLowerCase();
    return (uLower == 'hz' ||
            uLower == 'khz' ||
            lower.contains('cutoff') ||
            lower.contains('freq')) &&
        p.min >= 10.0 &&
        p.max / p.min >= 10.0;
  }

  void _handleSeed() {
    _seedStep++;
    for (int i = 0; i < widget.device.params.length; i++) {
      final p = widget.device.params[i];
      final lower = p.name.toLowerCase();
      if (p.isBool || p.isPath || p.enumTags.isNotEmpty || lower == 'gain') {
        continue;
      }
      final span = p.max - p.min;
      if (span <= 1e-6) continue;
      // Golden-ratio quasi-random sequence in musical sweet spot [0.20, 0.80]
      final hash =
          ((widget.device.id.value * 31 + (i + 1) * 17 + _seedStep * 43) *
              0.61803398875) %
          1.0;
      final norm = 0.20 + hash * 0.60;
      final nextVal = TactileRotaryKnob.normalizedToValue(
        norm,
        p.min,
        p.max,
        isLogarithmic: _isLogFreqParam(p),
      );
      widget.onParamChanged(p, nextVal);
    }
    MidiLearnManager.instance.sendFeedbackForTarget(
      'device_${widget.device.id.value}.seed_step',
      (_seedStep % 128) / 127.0,
    );
  }

  void _handleSnap() {
    for (final p in widget.device.params) {
      if (p.isBool || p.isPath || p.enumTags.isNotEmpty) continue;
      final span = p.max - p.min;
      if (span <= 1e-6) continue;
      final isLog = _isLogFreqParam(p);
      final cur = widget.resolveParamValue(p);
      final norm = TactileRotaryKnob.valueToNormalized(
        cur,
        p.min,
        p.max,
        isLogarithmic: isLog,
      );
      final defNorm = TactileRotaryKnob.valueToNormalized(
        p.defaultValue,
        p.min,
        p.max,
        isLogarithmic: isLog,
      );
      final snappedNorm =
          (norm - defNorm).abs() <= 0.08
              ? defNorm
              : ((norm * 8.0).round() / 8.0).clamp(0.0, 1.0);
      final nextVal = TactileRotaryKnob.normalizedToValue(
        snappedNorm,
        p.min,
        p.max,
        isLogarithmic: isLog,
      );
      widget.onParamChanged(p, nextVal);
    }
    MidiLearnManager.instance.sendFeedbackForTarget(
      'device_${widget.device.id.value}.snap_step',
      1.0,
    );
  }

  Widget _buildIconAction({
    required Key pillKey,
    required TonaIcon icon,
    required String tooltip,
    required VoidCallback onTap,
  }) {
    final studioTheme = _resolveRackControlsTheme(context);
    final iconColor =
        widget.isFrozen ? studioTheme.mutedText : studioTheme.secondaryText;
    return Tooltip(
      message: tooltip,
      excludeFromSemantics: true,
      child: Semantics(
        button: true,
        label: tooltip,
        child: InkWell(
          key: pillKey,
          onTap: () {
            final now = DateTime.now();
            final prev = _lastTapTimeByPill[pillKey];
            if (prev != null &&
                now.difference(prev) <= const Duration(milliseconds: 350)) {
              _lastTapTimeByPill.remove(pillKey);
              _resetAllParams();
            } else {
              _lastTapTimeByPill[pillKey] = now;
              onTap();
            }
          },
          borderRadius: BorderRadius.circular(5.0),
          child: Container(
            width: 24.0,
            height: 24.0,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: Colors.transparent, width: 0.8),
            ),
            child: TonaSvgIcon(
              icon,
              size: 12.5,
              color: iconColor,
              excludeSemantics: true,
            ),
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final listenable =
        StudioThemeScope.maybeOf(context)?.themeManager ??
        Listenable.merge(const <Listenable?>[]);
    return ListenableBuilder(
      listenable: listenable,
      builder: (BuildContext context, _) {
        return Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            _buildIconAction(
              pillKey: Key('device_seed_${widget.device.id.value}'),
              icon: TonaIcon.dice,
              tooltip: 'Randomize Seed',
              onTap: _handleSeed,
            ),
            const SizedBox(width: 2.0),
            _buildIconAction(
              pillKey: Key('device_snap_${widget.device.id.value}'),
              icon: TonaIcon.cameraSnap,
              tooltip: 'Save Snapshot',
              onTap: _handleSnap,
            ),
          ],
        );
      },
    );
  }
}
