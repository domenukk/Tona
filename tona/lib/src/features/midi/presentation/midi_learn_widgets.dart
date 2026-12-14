import 'package:flutter/material.dart';

import '../../../core/constants/app_constants.dart';
import '../../../core/icons/tona_icons.dart';
import '../../preferences/theme_manager.dart';
import '../midi_hardware_service.dart';
import '../midi_learn_manager.dart';
import '../midi_models.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

StudioThemeData? _resolveStudioTheme(BuildContext context) {
  final scope = StudioThemeScope.maybeOf(context);
  if (scope == null) return null;
  final scopeTheme = scope.theme;
  final mgrTheme = scope.themeManager?.theme;
  if (mgrTheme != null &&
      (mgrTheme.mode == StudioThemeMode.abletonLight ||
          mgrTheme.background.computeLuminance() > 0.45 ||
          scopeTheme.background.computeLuminance() <= 0.45)) {
    return mgrTheme;
  }
  return scopeTheme;
}

/// Wraps any interactive studio parameter control (knob, fader, button)
/// with hardware MIDI Learn assignment capabilities and registers the target
/// for persisted CC bindings immediately on mount.
class MidiLearnTargetWidget extends StatefulWidget {
  const MidiLearnTargetWidget({
    super.key,
    required this.target,
    required this.child,
    this.learnManager,
  });

  final MidiLearnTarget target;
  final Widget child;
  final MidiLearnManager? learnManager;

  @override
  State<MidiLearnTargetWidget> createState() => _MidiLearnTargetWidgetState();
}

class _MidiLearnTargetWidgetState extends State<MidiLearnTargetWidget> {
  MidiLearnManager get _manager =>
      widget.learnManager ?? MidiLearnManager.instance;

  @override
  void initState() {
    super.initState();
    _manager.registerTarget(widget.target);
  }

  @override
  void didUpdateWidget(covariant MidiLearnTargetWidget oldWidget) {
    super.didUpdateWidget(oldWidget);
    final oldManager = oldWidget.learnManager ?? MidiLearnManager.instance;
    if (oldManager != _manager || oldWidget.target.id != widget.target.id) {
      oldManager.unregisterTarget(
        oldWidget.target.id,
        expectedTarget: oldWidget.target,
      );
    }
    _manager.registerTarget(widget.target);
  }

  @override
  void dispose() {
    _manager.unregisterTarget(widget.target.id, expectedTarget: widget.target);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final manager = _manager;
    final target = widget.target;
    final child = widget.child;
    final themeManager = StudioThemeScope.maybeOf(context)?.themeManager;
    final listenable =
        themeManager != null
            ? Listenable.merge(<Listenable>[manager, themeManager])
            : manager;

    return ListenableBuilder(
      listenable: listenable,
      builder: (BuildContext context, Widget? _) {
        final studioTheme = _resolveStudioTheme(context);
        final isLightMode =
            studioTheme != null &&
            (studioTheme.mode == StudioThemeMode.abletonLight ||
                studioTheme.background.computeLuminance() > 0.45);
        final isLearnMode = manager.isLearnModeActive;
        final isSelected = manager.selectedTarget?.id == target.id;
        final existingBinding = manager.getBindingForTarget(target.id);

        if (!isLearnMode) {
          return child;
        }

        final selectedBorder =
            isLightMode ? const Color(0xFF7E22CE) : const Color(0xFFE879F9);
        final boundBorder =
            isLightMode ? const Color(0xFF0369A1) : const Color(0xFF38BDF8);
        final unboundBorder =
            isLightMode ? const Color(0xFFB45309) : const Color(0xFFFBBF24);

        return Stack(
          clipBehavior: Clip.none,
          children: <Widget>[
            Container(
              key: Key('midi_learn_target_frame_${target.id}'),
              decoration: BoxDecoration(
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(
                  color:
                      isSelected
                          ? selectedBorder
                          : (existingBinding != null
                              ? boundBorder
                              : unboundBorder),
                  width: 0.8,
                ),
                color:
                    isSelected
                        ? selectedBorder.withValues(
                          alpha: isLightMode ? 0.14 : 0.15,
                        )
                        : (existingBinding != null
                            ? boundBorder.withValues(
                              alpha: isLightMode ? 0.12 : 0.08,
                            )
                            : unboundBorder.withValues(
                              alpha: isLightMode ? 0.10 : 0.06,
                            )),
              ),
              child: child,
            ),
            Positioned.fill(
              child: TonaZeroLatencyTap(
                behavior: HitTestBehavior.opaque,
                onTap: () {
                  manager.selectTarget(target);
                },
                onDoubleTap: () {
                  if (existingBinding != null) {
                    manager.unbindTarget(target.id);
                  } else if (isSelected) {
                    manager.clearSelectedTarget();
                  }
                },
              ),
            ),
            if (existingBinding != null)
              Positioned(
                top: 0,
                right: 0,
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: () => manager.unbindTarget(target.id),
                  onSecondaryTap: () => manager.unbindTarget(target.id),
                  child: Container(
                    key: Key('midi_learn_bound_badge_${target.id}'),
                    height: 15.0,
                    padding: const EdgeInsets.symmetric(horizontal: 5.0),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        'CC ${existingBinding.cc}',
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w800,
                          color:
                              isLightMode
                                  ? const Color(0xFF0369A1)
                                  : const Color(0xFF38BDF8),
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            if (isSelected)
              Positioned(
                bottom: 0,
                left: 0,
                right: 0,
                child: Center(
                  child: GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap: () => manager.clearSelectedTarget(),
                    child: Container(
                      key: Key('midi_learn_target_selected_${target.id}'),
                      height: 15.0,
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
                          'LEARNING...',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w800,
                            color:
                                isLightMode
                                    ? const Color(0xFF7E22CE)
                                    : const Color(0xFFE879F9),
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
          ],
        );
      },
    );
  }
}

/// Global banner overlay informing the user that MIDI Learn mode is active.
class MidiLearnBanner extends StatelessWidget {
  const MidiLearnBanner({super.key, this.learnManager});

  final MidiLearnManager? learnManager;

  @override
  Widget build(BuildContext context) {
    final manager = learnManager ?? MidiLearnManager.instance;
    final themeManager = StudioThemeScope.maybeOf(context)?.themeManager;
    final listenable =
        themeManager != null
            ? Listenable.merge(<Listenable>[manager, themeManager])
            : manager;

    return ListenableBuilder(
      listenable: listenable,
      builder: (BuildContext context, Widget? _) {
        if (!manager.isLearnModeActive) {
          return const SizedBox.shrink();
        }
        final studioTheme = _resolveStudioTheme(context);
        final isLightMode =
            studioTheme != null &&
            (studioTheme.mode == StudioThemeMode.abletonLight ||
                studioTheme.background.computeLuminance() > 0.45);
        final titleColor =
            isLightMode ? const Color(0xFF7E22CE) : const Color(0xFFE879F9);

        final selected = manager.selectedTarget;
        final statusTextWidget = Align(
          alignment: Alignment.centerLeft,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: () => manager.clearSelectedTarget(),
            child: Container(
              key: const Key('midi_learn_banner_status_badge'),
              height: 22.0,
              padding: const EdgeInsets.symmetric(horizontal: 8.0),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  selected != null
                      ? 'Waiting for hardware CC for: ${selected.label}'
                      : 'Click any parameter target to bind incoming CC',
                  key: const Key('midi_learn_banner_status_text'),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 11,
                    height: 1.0,
                    color:
                        isLightMode
                            ? studioTheme.primaryText
                            : const Color(0xFFF3E8FF),
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
              ),
            ),
          ),
        );

        final clearRed =
            isLightMode ? const Color(0xFFB91C1C) : const Color(0xFFF87171);
        final clearAllBtn =
            manager.bindings.isNotEmpty
                ? TextButton(
                  key: const Key('midi_learn_clear_all_btn'),
                  style: TextButton.styleFrom(
                    backgroundColor: clearRed.withValues(alpha: 0.14),
                    foregroundColor: clearRed,
                    minimumSize: const Size(0, 26.0),
                    fixedSize: const Size.fromHeight(26.0),
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    visualDensity: VisualDensity.compact,
                    padding: const EdgeInsets.symmetric(horizontal: 10.0),
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(5.0),
                      side: BorderSide(color: clearRed, width: 0.8),
                    ),
                  ),
                  onPressed: () {
                    manager.clearAllBindings();
                  },
                  child: Text(
                    'Clear All',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.5,
                      height: 1.0,
                      color: clearRed,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                )
                : null;

        final doneBtn = ElevatedButton(
          key: const Key('midi_learn_exit_btn'),
          style: ElevatedButton.styleFrom(
            backgroundColor:
                isLightMode ? const Color(0xFF7E22CE) : const Color(0xFF9333EA),
            foregroundColor: Colors.white,
            minimumSize: const Size(0, 26.0),
            fixedSize: const Size.fromHeight(26.0),
            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
            visualDensity: VisualDensity.compact,
            padding: const EdgeInsets.symmetric(horizontal: 10.0),
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(5.0),
              side: BorderSide(
                color:
                    isLightMode
                        ? const Color(0xFF7E22CE)
                        : const Color(0xFFE879F9),
                width: 0.8,
              ),
            ),
          ),
          onPressed: () {
            manager.setLearnMode(false);
          },
          child: const Text(
            'Done',
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.5,
              height: 1.0,
              fontWeight: FontWeight.w700,
              fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
        );

        final titleBadge = GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: () => manager.setLearnMode(false),
          child: Container(
            key: const Key('midi_learn_banner_title_badge'),
            height: 26.0,
            padding: const EdgeInsets.symmetric(horizontal: 8.0),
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
                  TonaSvgIcon(TonaIcon.sliders, color: titleColor, size: 14),
                  const SizedBox(width: 6),
                  Text(
                    'MIDI Learn',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 11.0,
                      height: 1.0,
                      fontWeight: FontWeight.w900,
                      color: titleColor,
                      letterSpacing: 0.6,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
        );

        return Container(
          key: const Key('midi_learn_active_banner'),
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 8),
          decoration: BoxDecoration(
            color: isLightMode ? studioTheme.surface : const Color(0xFF1E1035),
            border: Border.all(
              color:
                  isLightMode
                      ? const Color(0xFF7E22CE)
                      : const Color(0xFFC026D3),
              width: 0.8,
            ),
            borderRadius: BorderRadius.circular(5.0),
            boxShadow: <BoxShadow>[
              BoxShadow(
                color: isLightMode ? Colors.black12 : Colors.black45,
                blurRadius: 8,
                offset: const Offset(0, 4),
              ),
            ],
          ),
          child: LayoutBuilder(
            builder: (BuildContext context, BoxConstraints constraints) {
              if (constraints.maxWidth < 460.0) {
                return Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    Row(
                      children: <Widget>[
                        titleBadge,
                        const Spacer(),
                        if (clearAllBtn != null) ...<Widget>[
                          clearAllBtn,
                          const SizedBox(width: 6),
                        ],
                        doneBtn,
                      ],
                    ),
                    const SizedBox(height: 6.0),
                    statusTextWidget,
                  ],
                );
              }
              return Row(
                children: <Widget>[
                  titleBadge,
                  const SizedBox(width: 12),
                  Expanded(child: statusTextWidget),
                  const SizedBox(width: 8),
                  if (clearAllBtn != null) ...<Widget>[
                    clearAllBtn,
                    const SizedBox(width: 6),
                  ],
                  doneBtn,
                ],
              );
            },
          ),
        );
      },
    );
  }
}

/// Status bar indicator for incoming MIDI traffic and device connectivity.
class MidiActivityIndicator extends StatelessWidget {
  const MidiActivityIndicator({
    super.key,
    this.hardwareService,
    this.learnManager,
  });

  final MidiHardwareService? hardwareService;
  final MidiLearnManager? learnManager;

  @override
  Widget build(BuildContext context) {
    final service = hardwareService ?? MidiHardwareService.instance;
    final manager = learnManager ?? MidiLearnManager.instance;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        StudioThemeScope.maybeOf(context)?.themeManager,
      ]),
      builder: (BuildContext context, Widget? _) {
        final studioTheme = _resolveStudioTheme(context);
        final isLightMode =
            studioTheme != null &&
            (studioTheme.mode == StudioThemeMode.abletonLight ||
                studioTheme.background.computeLuminance() > 0.45);
        final activeGreen =
            isLightMode ? const Color(0xFF15803D) : const Color(0xFF10B981);
        final connectedCyan =
            isLightMode ? const Color(0xFF0369A1) : const Color(0xFF38BDF8);

        return StreamBuilder<List<MidiDevice>>(
          stream: service.onDevicesChanged,
          initialData: service.connectedDevices,
          builder: (
            BuildContext context,
            AsyncSnapshot<List<MidiDevice>> deviceSnapshot,
          ) {
            final devices = deviceSnapshot.data ?? service.connectedDevices;
            final hasDevices = devices.any((MidiDevice d) => d.isConnected);

            return ValueListenableBuilder<int>(
              valueListenable: service.activeMessageCount,
              builder: (BuildContext context, int count, Widget? _) {
                return GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: () => manager.toggleLearnMode(),
                  child: Container(
                    key: const Key('midi_activity_indicator_badge'),
                    height: 20.0,
                    padding: const EdgeInsets.symmetric(horizontal: 6.0),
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
                            key: const Key('midi_activity_indicator_dot'),
                            width: 7,
                            height: 7,
                            decoration: BoxDecoration(
                              shape: BoxShape.circle,
                              color:
                                  count > 0
                                      ? activeGreen
                                      : (hasDevices
                                          ? connectedCyan
                                          : (studioTheme?.divider ??
                                              const Color(0xFF4B5563))),
                              boxShadow:
                                  count > 0
                                      ? <BoxShadow>[
                                        BoxShadow(
                                          color: activeGreen,
                                          blurRadius: 4,
                                          spreadRadius: 1,
                                        ),
                                      ]
                                      : null,
                            ),
                          ),
                          const SizedBox(width: 5),
                          Text(
                            'MIDI ${hasDevices ? "IN" : "OFF"}',
                            key: const Key('midi_activity_indicator_label'),
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontWeight: FontWeight.w700,
                              color:
                                  studioTheme != null
                                      ? (hasDevices
                                          ? studioTheme.primaryText
                                          : studioTheme.secondaryText)
                                      : (hasDevices
                                          ? const Color(0xFF9CA3AF)
                                          : const Color(0xFF6B7280)),
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                );
              },
            );
          },
        );
      },
    );
  }
}
