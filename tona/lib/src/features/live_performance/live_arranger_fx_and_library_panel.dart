import 'package:flutter/gestures.dart' show kDoubleTapTimeout;
import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart' show SchedulerBinding;

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/bridge/tona_studio_controller_live_session_part.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart'
    show StudioTextInputRegion;
import '../browser/left_collapsible_browser.dart' show LeftCollapsibleBrowser;
import '../preferences/studio_export_file_saver.dart';
import '../preferences/theme_manager.dart';
import 'xy_spring_morph_pad.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

export 'xy_spring_morph_pad.dart';

part 'live_arranger_module_library_part.dart';
part 'live_arranger_section_row_tile_part.dart';
part 'live_arranger_routing_and_pads_part.dart';

final Map<String, Duration> _kLiveArrangerTapStamps = <String, Duration>{};

void _dispatchLiveArrangerZeroLatencyTap(
  Object owner,
  String slot, {
  required VoidCallback onSingleTap,
  VoidCallback? onDoubleTap,
}) {
  if (onDoubleTap == null) {
    onSingleTap();
    return;
  }
  if (_kLiveArrangerTapStamps.length > 256) {
    _kLiveArrangerTapStamps.clear();
  }
  final key = '${identityHashCode(owner)}:$slot';
  final now = SchedulerBinding.instance.currentSystemFrameTimeStamp;
  final prev = _kLiveArrangerTapStamps[key];
  if (prev != null) {
    final elapsed = now - prev;
    if (elapsed > Duration.zero && elapsed <= kDoubleTapTimeout) {
      _kLiveArrangerTapStamps.remove(key);
      onDoubleTap();
      return;
    }
  }
  _kLiveArrangerTapStamps[key] = now;
  SchedulerBinding.instance.ensureVisualUpdate();
  onSingleTap();
}

class _MonochromeActionPill extends StatelessWidget {
  const _MonochromeActionPill({
    required this.label,
    required this.controller,
    required this.tapSlot,
    required this.onTap,
    this.onDoubleTap,
    this.tonaIcon,
    super.key,
  });

  final String label;
  final TonaStudioController controller;
  final String tapSlot;
  final VoidCallback onTap;
  final VoidCallback? onDoubleTap;
  final TonaIcon? tonaIcon;

  @override
  Widget build(BuildContext context) {
    final studioTheme = _resolveLiveArrangerTheme(context, controller);
    return MouseRegion(
      cursor: SystemMouseCursors.click,
      child: Material(
        color: Colors.transparent,
        child: InkWell(
          mouseCursor: SystemMouseCursors.click,
          onTap:
              () => _dispatchLiveArrangerZeroLatencyTap(
                controller,
                tapSlot,
                onSingleTap: onTap,
                onDoubleTap: onDoubleTap,
              ),
          borderRadius: BorderRadius.circular(5.0),
          hoverColor: studioTheme.secondaryText.withValues(alpha: 0.10),
          child: Container(
            key: Key('small_icon_btn_box_$label'),
            height: 24.0,
            padding: const EdgeInsets.symmetric(horizontal: 5.0),
            decoration: BoxDecoration(
              color: studioTheme.card,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: studioTheme.divider, width: 0.8),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  if (tonaIcon != null) ...<Widget>[
                    TonaSvgIcon(
                      tonaIcon!,
                      size: 11.5,
                      color: studioTheme.secondaryText,
                    ),
                    const SizedBox(width: 2.5),
                  ],
                  Text(
                    label,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w600,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: studioTheme.secondaryText,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

double _resolveTransportBeatsPerBar(TonaStudioController controller) {
  final parts = controller.transport.timeSignature.split('/');
  final numVal =
      parts.isNotEmpty ? (double.tryParse(parts[0].trim()) ?? 4.0) : 4.0;
  final denVal =
      parts.length > 1 ? (double.tryParse(parts[1].trim()) ?? 4.0) : 4.0;
  if (numVal <= 0.0 || denVal <= 0.0) return 4.0;
  return numVal * (4.0 / denVal);
}

StudioThemeData _resolveLiveArrangerTheme(
  BuildContext context,
  TonaStudioController controller,
) {
  final scope = StudioThemeScope.maybeOf(context);
  final scopeMgrTheme = scope?.themeManager?.theme;
  final scopeTheme = scope?.theme;
  final mgrTheme = controller.themeManager.theme;
  if (scopeMgrTheme != null &&
      (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
          scopeMgrTheme.background.computeLuminance() > 0.45 ||
          (scopeTheme != null &&
              scopeTheme.background.computeLuminance() <= 0.45 &&
              mgrTheme.background.computeLuminance() <= 0.45))) {
    return scopeMgrTheme;
  }
  return (scopeTheme != null &&
          (scopeTheme.mode == StudioThemeMode.abletonLight ||
              scopeTheme.background.computeLuminance() > 0.45 ||
              scopeTheme.mode != mgrTheme.mode) &&
          mgrTheme.background.computeLuminance() <= 0.45)
      ? scopeTheme
      : mgrTheme;
}

/// Live Section Arranger Panel (`VS.6.4`):
/// Flat divider timeline of all song sections, 1-tap quantized **Jump to Section**,
/// move up/down reordering, duration steppers, and 1-tap section duplication.
class LiveSectionArrangerPanel extends StatefulWidget {
  const LiveSectionArrangerPanel({required this.controller, super.key});

  final TonaStudioController controller;

  @override
  State<LiveSectionArrangerPanel> createState() =>
      _LiveSectionArrangerPanelState();
}

class _LiveSectionArrangerPanelState extends State<LiveSectionArrangerPanel> {
  String? _lastActiveSection;

  TonaStudioController get controller => widget.controller;

  void _onTelemetryTick() {
    if (!mounted) return;
    final sec = controller.telemetryNotifier.value.activeSection;
    if (sec != _lastActiveSection) {
      _lastActiveSection = sec;
      setState(() {});
    }
  }

  @override
  void initState() {
    super.initState();
    _lastActiveSection = controller.telemetryNotifier.value.activeSection;
    controller.telemetryNotifier.addListener(_onTelemetryTick);
  }

  @override
  void didUpdateWidget(covariant LiveSectionArrangerPanel oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      oldWidget.controller.telemetryNotifier.removeListener(_onTelemetryTick);
      widget.controller.telemetryNotifier.addListener(_onTelemetryTick);
      _lastActiveSection =
          widget.controller.telemetryNotifier.value.activeSection;
    }
  }

  @override
  void dispose() {
    controller.telemetryNotifier.removeListener(_onTelemetryTick);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      controller,
      controller.transport,
      controller.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) => _buildSectionArrangerContent(context),
  );

  Widget _buildSectionArrangerContent(BuildContext context) {
    final sections = controller.lens.sections;
    final notifierSec = controller.telemetryNotifier.value.activeSection;
    final activeSecName =
        (notifierSec != null && notifierSec.isNotEmpty)
            ? notifierSec
            : controller.telemetry.activeSection;
    final studioTheme = _resolveLiveArrangerTheme(context, controller);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeLavender =
        isLightMode ? const Color(0xFF6D28D9) : AppConstants.accentLavender;

    return StudioThemeScope(
      theme: studioTheme,
      themeManager:
          StudioThemeScope.maybeOf(context)?.themeManager ??
          controller.themeManager,
      child: Container(
        key: AppConstants.sectionArrangerListKey,
        color: studioTheme.background,
        padding: const EdgeInsets.all(AppConstants.horizontalPadding),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Row(
              children: <Widget>[
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: () {
                    if (sections.isNotEmpty) {
                      controller.jumpToSection(sections.first.name);
                    }
                    controller.seekToBeat(0.0);
                  },
                  child: Container(
                    key: const Key('sections_header_title_badge'),
                    height: 22.0,
                    padding: const EdgeInsets.symmetric(horizontal: 7.0),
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
                          TonaSvgIcon(
                            TonaIcon.timeline,
                            size: 13.0,
                            color: activeLavender,
                          ),
                          const SizedBox(width: 5.0),
                          Text(
                            'Sections',
                            style: TextStyle(
                              fontSize: 11.0,
                              height: 1.0,
                              fontWeight: FontWeight.w700,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color: studioTheme.primaryText,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
                const Spacer(),
                RepaintBoundary(
                  child: ValueListenableBuilder<RuntimeTelemetryFrame>(
                    valueListenable: controller.telemetryNotifier,
                    builder: (
                      BuildContext context,
                      RuntimeTelemetryFrame notifierTele,
                      _,
                    ) {
                      final rawBeat =
                          notifierTele.currentBeat != 0.0
                              ? notifierTele.currentBeat
                              : controller.telemetry.currentBeat;
                      final curBeat = rawBeat.clamp(0.0, 99999.0);
                      final bpb = _resolveTransportBeatsPerBar(controller);
                      final barNum = (curBeat ~/ bpb) + 1;
                      final beatInBar = (curBeat % bpb).floor() + 1;
                      return GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: () => controller.seekToBeat(0.0),
                        child: Container(
                          key: const Key('sections_summary_badge'),
                          height: 18.0,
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
                              '${sections.length} sections · Bar $barNum.$beatInBar',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight: FontWeight.w600,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: studioTheme.mutedText,
                              ),
                            ),
                          ),
                        ),
                      );
                    },
                  ),
                ),
              ],
            ),
            const SizedBox(height: 10.0),
            Expanded(
              child:
                  sections.isEmpty
                      ? Center(
                        child: GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onDoubleTap: () => controller.seekToBeat(0.0),
                          child: Container(
                            key: const Key('sections_empty_state_badge'),
                            height: 24.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 10.0,
                            ),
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
                                'No arrangement sections found in script.',
                                style: TextStyle(
                                  fontSize: 10.5,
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
                      )
                      : ListView.separated(
                        itemCount: sections.length,
                        separatorBuilder: (_, _) => const SizedBox(height: 4.0),
                        itemBuilder: (BuildContext context, int idx) {
                          final sec = sections[idx];
                          final isPlayingSec =
                              activeSecName != null &&
                              activeSecName
                                      .replaceFirst('#', '')
                                      .trim()
                                      .toLowerCase() ==
                                  sec.name
                                      .replaceFirst('#', '')
                                      .trim()
                                      .toLowerCase();
                          return _SectionRowTile(
                            section: sec,
                            totalSections: sections.length,
                            isPlayingSection: isPlayingSec,
                            controller: controller,
                          );
                        },
                      ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Live FX Chain & Momentary Punch-In FX Performance Pad Panel (`VS.6.4`).
class LiveFxChainAndPunchInPanel extends StatelessWidget {
  const LiveFxChainAndPunchInPanel({required this.controller, super.key});

  final TonaStudioController controller;

  static const List<String> _preferredEffectOrder = <String>[
    'Chorus',
    'Reverb',
    'Delay',
    'Distortion',
    'Phaser',
    'Flanger',
    'Compressor',
  ];

  List<String> _resolveQuickEffects() {
    final catalogEffects =
        controller.moduleCatalog
            .where((ModuleCatalogEntry m) {
              final lowerCat = m.category.toLowerCase();
              final lowerName = m.canonicalName.toLowerCase();
              return !m.isInstrument &&
                  lowerCat != 'utility' &&
                  lowerCat != 'modulator' &&
                  !_kNonInsertableLibraryModules.contains(lowerName);
            })
            .map((ModuleCatalogEntry m) => m.canonicalName)
            .toSet();
    if (catalogEffects.isEmpty) {
      return _preferredEffectOrder;
    }
    return <String>[
      for (final name in _preferredEffectOrder)
        if (catalogEffects.contains(name)) name,
      for (final name in catalogEffects)
        if (!_preferredEffectOrder.contains(name)) name,
    ];
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      controller,
      controller.live,
      controller.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) => _buildFxChainContent(context),
  );

  Widget _buildFxChainContent(BuildContext context) {
    final instruments = controller.lens.instruments;
    final quickEffects = _resolveQuickEffects();
    final studioTheme = _resolveLiveArrangerTheme(context, controller);
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeRose =
        isLightMode ? const Color(0xFFBE123C) : AppConstants.accentRose;

    final bool isEmbeddedBelowLive = controller.sessionMatrixMode;
    final bool hasActivePunchIn = controller.activePunchInPads.isNotEmpty;
    final Color intensityColor =
        hasActivePunchIn ? activeRose : studioTheme.secondaryText;

    return StudioThemeScope(
      theme: studioTheme,
      themeManager:
          StudioThemeScope.maybeOf(context)?.themeManager ??
          controller.themeManager,
      child: Container(
        key: AppConstants.fxChainAndPunchInPanelKey,
        color: studioTheme.background,
        padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 3.0),
        child: LayoutBuilder(
          builder: (BuildContext context, BoxConstraints panelBox) {
            const double kRowHeight = 22.0;
            const double kRowGap = 2.0;
            const double kDividerAndHeaderH = 23.0;
            final double availH =
                panelBox.maxHeight.isFinite
                    ? (panelBox.maxHeight - kDividerAndHeaderH).clamp(
                      0.0,
                      4096.0,
                    )
                    : 240.0;
            final bool useQuantizedList =
                instruments.isNotEmpty && availH >= 72.0;
            final double maxListBudget =
                useQuantizedList
                    ? (availH - 48.0).clamp(
                      kRowHeight,
                      (availH * 0.58).clamp(kRowHeight, 4096.0),
                    )
                    : 0.0;
            final int visibleTrackRows =
                useQuantizedList
                    ? (((maxListBudget + kRowGap) / (kRowHeight + kRowGap))
                        .floor()
                        .clamp(1, instruments.length))
                    : 1;
            final double quantizedListHeight =
                visibleTrackRows * kRowHeight +
                (visibleTrackRows - 1) * kRowGap;

            final Widget routingListContent =
                instruments.isEmpty
                    ? Center(
                      child: TonaSvgIcon(
                        TonaIcon.sliders,
                        size: 18.0,
                        color: studioTheme.mutedText,
                      ),
                    )
                    : ClipRect(
                      child: ListView.separated(
                        padding: EdgeInsets.zero,
                        physics: const ClampingScrollPhysics(),
                        itemCount: instruments.length,
                        separatorBuilder:
                            (_, _) => const SizedBox(height: kRowGap),
                        itemBuilder: (BuildContext context, int idx) {
                          return _InstrumentRoutingRow(
                            instrument: instruments[idx],
                            rowIndex: idx,
                            quickEffects: quickEffects,
                            controller: controller,
                          );
                        },
                      ),
                    );

            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                if (useQuantizedList)
                  SizedBox(
                    height: quantizedListHeight,
                    child: routingListContent,
                  )
                else
                  Expanded(flex: 6, child: routingListContent),
                const SizedBox(height: 1.0),
                Divider(
                  height: 1.0,
                  thickness: 0.8,
                  color: studioTheme.divider,
                ),
                const SizedBox(height: 1.0),
                SizedBox(
                  height: 18.0,
                  child: Row(
                    children: <Widget>[
                      Tooltip(
                        message: 'Punch-In Performance FX Pads',
                        child: GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onDoubleTap: () {
                            controller.clearActivePunchInFx();
                            controller.setPunchInIntensity(0.75);
                          },
                          child: Container(
                            key: const Key('punch_in_fx_title_badge'),
                            height: 18.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 6.0,
                            ),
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
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: <Widget>[
                                  TonaSvgIcon(
                                    TonaIcon.bolt,
                                    size: 11.5,
                                    color:
                                        hasActivePunchIn
                                            ? activeRose
                                            : studioTheme.secondaryText,
                                  ),
                                  const SizedBox(width: 4.0),
                                  Text(
                                    'Punch-In FX',
                                    key: const Key('punch_in_fx_header_label'),
                                    style: TextStyle(
                                      fontSize: 10.0,
                                      height: 1.0,
                                      fontWeight: FontWeight.w700,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                      color: studioTheme.primaryText,
                                    ),
                                  ),
                                  if (hasActivePunchIn) ...<Widget>[
                                    const SizedBox(width: 5.0),
                                    Container(
                                      key: const Key(
                                        'punch_in_active_count_badge',
                                      ),
                                      padding: const EdgeInsets.symmetric(
                                        horizontal: 4.0,
                                        vertical: 1.0,
                                      ),
                                      decoration: BoxDecoration(
                                        color: activeRose.withValues(
                                          alpha: 0.22,
                                        ),
                                        borderRadius: BorderRadius.circular(
                                          5.0,
                                        ),
                                      ),
                                      child: Text(
                                        '${controller.activePunchInPads.length} Active',
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.0,
                                          height: 1.0,
                                          fontWeight: FontWeight.w800,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                          color: activeRose,
                                        ),
                                      ),
                                    ),
                                  ],
                                ],
                              ),
                            ),
                          ),
                        ),
                      ),
                      const Spacer(),
                      if (!isEmbeddedBelowLive) ...<Widget>[
                        GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onDoubleTap:
                              () => controller.setPunchInIntensity(0.75),
                          child: Container(
                            key: const Key('punch_in_intensity_badge'),
                            height: 16.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 5.0,
                            ),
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
                                'Intensity: ${(controller.punchInIntensity * 100).round()}%',
                                key: const Key('punch_in_intensity_label'),
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  height: 1.0,
                                  fontWeight: FontWeight.w700,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                  color: intensityColor,
                                ),
                              ),
                            ),
                          ),
                        ),
                        const SizedBox(width: 6.0),
                        SizedBox(
                          width: 88.0,
                          height: 16.0,
                          child: SliderTheme(
                            data: SliderTheme.of(context).copyWith(
                              trackHeight: 2.5,
                              thumbShape: const RoundSliderThumbShape(
                                enabledThumbRadius: 4.5,
                              ),
                              overlayShape: SliderComponentShape.noOverlay,
                              activeTrackColor: intensityColor,
                              inactiveTrackColor: studioTheme.divider,
                              thumbColor:
                                  hasActivePunchIn
                                      ? activeRose
                                      : studioTheme.primaryText,
                            ),
                            child: Slider(
                              key: AppConstants.punchInIntensitySliderKey,
                              value: controller.punchInIntensity.clamp(
                                0.05,
                                1.0,
                              ),
                              min: 0.05,
                              max: 1.0,
                              onChanged: controller.setPunchInIntensity,
                            ),
                          ),
                        ),
                      ],
                    ],
                  ),
                ),
                const SizedBox(height: 2.0),
                Expanded(
                  flex: 6,
                  child: LayoutBuilder(
                    builder: (BuildContext context, BoxConstraints padRowBox) {
                      final gridWidth = (padRowBox.maxWidth -
                              (isEmbeddedBelowLive ? 0.0 : 116.0))
                          .clamp(140.0, 2048.0);
                      final cols =
                          gridWidth >= 700.0 ? 6 : (gridWidth >= 280.0 ? 4 : 2);
                      final rows =
                          (PunchInFxKind.values.length + cols - 1) ~/ cols;
                      final targetCellHeight =
                          ((padRowBox.maxHeight - (rows - 1) * 4.0) / rows)
                              .clamp(22.0, 46.0);
                      final cellWidth = ((gridWidth - (cols - 1) * 5.0) / cols)
                          .clamp(48.0, 420.0);
                      final aspect = (cellWidth / targetCellHeight).clamp(
                        1.2,
                        8.5,
                      );
                      return Row(
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: <Widget>[
                          Expanded(
                            child: GridView.builder(
                              padding: EdgeInsets.zero,
                              gridDelegate:
                                  SliverGridDelegateWithFixedCrossAxisCount(
                                    crossAxisCount: cols,
                                    mainAxisSpacing: 4.0,
                                    crossAxisSpacing: 5.0,
                                    childAspectRatio: aspect,
                                  ),
                              itemCount: PunchInFxKind.values.length,
                              itemBuilder: (BuildContext context, int idx) {
                                final fx = PunchInFxKind.values[idx];
                                final isHeld = controller.activePunchInPads
                                    .contains(fx);
                                return _PunchInFxPadTile(
                                  fx: fx,
                                  isHeld: isHeld,
                                  controller: controller,
                                );
                              },
                            ),
                          ),
                          if (!isEmbeddedBelowLive) ...<Widget>[
                            const SizedBox(width: 6.0),
                            XySpringMorphPad(controller: controller),
                          ],
                        ],
                      );
                    },
                  ),
                ),
              ],
            );
          },
        ),
      ),
    );
  }
}
