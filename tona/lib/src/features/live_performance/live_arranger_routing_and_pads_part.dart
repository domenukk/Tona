part of 'live_arranger_fx_and_library_panel.dart';

class _InstrumentRoutingRow extends StatelessWidget {
  const _InstrumentRoutingRow({
    required this.instrument,
    required this.rowIndex,
    required this.quickEffects,
    required this.controller,
  });

  final InstrumentRoutingLens instrument;
  final int rowIndex;
  final List<String> quickEffects;
  final TonaStudioController controller;

  @override
  Widget build(BuildContext context) {
    const palette = <Color>[
      AppConstants.accentCyan,
      AppConstants.accentAmber,
      AppConstants.accentTeal,
      AppConstants.accentLavender,
      AppConstants.accentRose,
    ];
    final accent = palette[rowIndex % palette.length];
    final studioTheme = _resolveLiveArrangerTheme(context, controller);
    final isLightTheme =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeTeal =
        isLightTheme ? const Color(0xFF0F766E) : AppConstants.accentTeal;
    final fgAccent =
        (isLightTheme && accent.computeLuminance() > 0.22)
            ? Color.lerp(accent, const Color(0xFF0F172A), 0.58)!
            : accent;
    final stripIdx = controller.arrangementTrackStrips.indexWhere(
      (s) => s.trackId == instrument.instrumentId,
    );
    final resolvedTrackNum = stripIdx >= 0 ? stripIdx + 1 : rowIndex + 1;
    final resolvedGenType =
        controller.store.devicesSlice?.trackDevices
            .where((t) => t.trackId.value == resolvedTrackNum)
            .firstOrNull
            ?.devices
            .firstOrNull
            ?.deviceType ??
        instrument.moduleType;

    final isSelectedTrack =
        controller.selectedInstrumentId == instrument.instrumentId;
    return Container(
      key: Key('routing_row_container_${instrument.instrumentId}'),
      height: 22.0,
      padding: const EdgeInsets.symmetric(horizontal: 6.0),
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(color: Colors.transparent, width: 0.8),
      ),
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: Row(
          children: <Widget>[
            TonaZeroLatencyTap.ink(
              onTap: () => controller.selectInstrument(instrument.instrumentId),
              onDoubleTap:
                  () => controller.updateTrackVolume(
                    instrument.instrumentId,
                    0.0,
                  ),
              borderRadius: BorderRadius.circular(5.0),
              child: Container(
                key: Key('routing_source_pill_${instrument.instrumentId}'),
                height: 20.0,
                padding: const EdgeInsets.symmetric(horizontal: 7.0),
                decoration: BoxDecoration(
                  color: studioTheme.card,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(
                    color: isSelectedTrack ? fgAccent : studioTheme.divider,
                    width: 0.8,
                  ),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Container(
                        width: 6.0,
                        height: 6.0,
                        decoration: BoxDecoration(
                          color: fgAccent,
                          shape: BoxShape.circle,
                        ),
                      ),
                      const SizedBox(width: 5.0),
                      GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap:
                            () => controller.updateTrackVolume(
                              instrument.instrumentId,
                              0.0,
                            ),
                        child: Container(
                          key: Key(
                            'routing_source_name_badge_${instrument.instrumentId}',
                          ),
                          height: 16.0,
                          padding: const EdgeInsets.symmetric(horizontal: 3.5),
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
                              instrument.instrumentId,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight:
                                    isSelectedTrack
                                        ? FontWeight.w700
                                        : FontWeight.w600,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: studioTheme.primaryText,
                              ),
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 4.0),
                      GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap:
                            () => controller.updateTrackVolume(
                              instrument.instrumentId,
                              0.0,
                            ),
                        child: Container(
                          key: Key(
                            'routing_source_type_badge_${instrument.instrumentId}',
                          ),
                          height: 16.0,
                          padding: const EdgeInsets.symmetric(horizontal: 3.5),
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
                              resolvedGenType,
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
              ),
            ),
            for (
              int fxIdx = 0;
              fxIdx < instrument.effects.length;
              fxIdx++
            ) ...<Widget>[
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: 5.0),
                child: Container(
                  width: 10.0,
                  height: 1.2,
                  color: studioTheme.divider,
                ),
              ),
              InkWell(
                key: Key(
                  instrument.effects.indexWhere(
                            (e) =>
                                e.effectId ==
                                instrument.effects[fxIdx].effectId,
                          ) ==
                          fxIdx
                      ? 'remove_fx_${instrument.instrumentId}_${instrument.effects[fxIdx].effectId}'
                      : 'remove_fx_${instrument.instrumentId}_${instrument.effects[fxIdx].effectId}_$fxIdx',
                ),
                onTap:
                    () => controller.removeEffect(
                      instrumentId: instrument.instrumentId,
                      effectId: instrument.effects[fxIdx].effectId,
                    ),
                borderRadius: BorderRadius.circular(5.0),
                child: Container(
                  height: 20.0,
                  padding: const EdgeInsets.symmetric(horizontal: 8.0),
                  decoration: BoxDecoration(
                    color: studioTheme.card,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(
                      color: activeTeal.withValues(alpha: 0.65),
                      width: 0.8,
                    ),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        SizedBox(
                          width: 22.0,
                          height: 12.0,
                          child: CustomPaint(
                            painter: _MiniDspCurvePainter(
                              color: activeTeal,
                              modeIndex: 2,
                              isLightMode: isLightTheme,
                            ),
                          ),
                        ),
                        const SizedBox(width: 5.0),
                        GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onDoubleTap:
                              () => controller.removeEffect(
                                instrumentId: instrument.instrumentId,
                                effectId: instrument.effects[fxIdx].effectId,
                              ),
                          child: Container(
                            key: Key(
                              'routing_fx_name_badge_${instrument.instrumentId}_${instrument.effects[fxIdx].effectId}_$fxIdx',
                            ),
                            height: 16.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 4.5,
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
                                instrument.effects[fxIdx].effectId,
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  height: 1.0,
                                  fontWeight: FontWeight.w700,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                  color: activeTeal,
                                ),
                              ),
                            ),
                          ),
                        ),
                        const SizedBox(width: 4.0),
                        TonaSvgIcon(
                          TonaIcon.close,
                          size: 11.0,
                          color: studioTheme.secondaryText,
                        ),
                      ],
                    ),
                  ),
                ),
              ),
            ],
            const SizedBox(width: 6.0),
            for (final candidateFx in quickEffects
                .where(
                  (fx) =>
                      !instrument.effects.any(
                        (e) =>
                            e.effectId.toLowerCase() == fx.toLowerCase() ||
                            e.moduleType.toLowerCase() == fx.toLowerCase(),
                      ),
                )
                .take(3))
              Padding(
                padding: const EdgeInsets.only(right: 4.0),
                child: _SmallIconButton(
                  key: Key('insert_fx_${instrument.instrumentId}_$candidateFx'),
                  label: candidateFx,
                  tonaIcon: TonaIcon.add,
                  height: 20.0,
                  onTap:
                      () => controller.insertEffect(
                        instrumentId: instrument.instrumentId,
                        effectModule: candidateFx,
                      ),
                ),
              ),
            PopupMenuButton<String>(
              key: Key('fx_chain_add_button_$rowIndex'),
              tooltip: 'Add Effect to ${instrument.instrumentId}',
              color: studioTheme.card,
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(5.0),
                side: BorderSide(color: studioTheme.divider, width: 0.8),
              ),
              constraints: const BoxConstraints(
                maxHeight: 340.0,
                minWidth: 168.0,
              ),
              onSelected:
                  (String fx) => controller.insertEffect(
                    instrumentId: instrument.instrumentId,
                    effectModule: fx,
                  ),
              itemBuilder:
                  (BuildContext ctx) => <PopupMenuEntry<String>>[
                    for (final fx in quickEffects)
                      PopupMenuItem<String>(
                        key: Key('punch_in_fx_choice_$fx'),
                        value: fx,
                        height: 28.0,
                        child: Container(
                          key: Key('punch_in_fx_choice_badge_$fx'),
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
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.5,
                                height: 1.0,
                                fontWeight: FontWeight.w600,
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
              child: Container(
                key: Key('inst_add_fx_btn_$rowIndex'),
                height: 20.0,
                padding: const EdgeInsets.symmetric(horizontal: 7.0),
                decoration: BoxDecoration(
                  color: studioTheme.interactiveSurface,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: studioTheme.divider, width: 0.8),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    '+ FX',
                    style: TextStyle(
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w600,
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
    );
  }
}

typedef _MiniDspCurvePainter = MiniDspCurvePainter;

class MiniDspCurvePainter extends CustomPainter {
  const MiniDspCurvePainter({
    required this.color,
    required this.modeIndex,
    this.isLightMode = false,
  });

  final Color color;
  final int modeIndex;
  final bool isLightMode;

  Color get effectiveCurveColor =>
      (isLightMode && color.computeLuminance() > 0.35)
          ? Color.lerp(color, const Color(0xFF0F172A), 0.38)!
          : color;

  @override
  void paint(Canvas canvas, Size size) {
    final curveColor = effectiveCurveColor;
    final fillPaint =
        Paint()
          ..color = curveColor.withValues(alpha: 0.18)
          ..style = PaintingStyle.fill;
    final strokePaint =
        Paint()
          ..color = curveColor
          ..strokeWidth = 1.4
          ..style = PaintingStyle.stroke;

    final w = size.width;
    final h = size.height;
    final path = Path();
    if (modeIndex == 0) {
      path
        ..moveTo(0, h * 0.75)
        ..cubicTo(w * 0.30, h * 0.10, w * 0.65, h * 0.90, w, h * 0.25);
    } else if (modeIndex == 1) {
      path
        ..moveTo(0, h * 0.35)
        ..lineTo(w * 0.55, h * 0.35)
        ..quadraticBezierTo(w * 0.72, h * 0.05, w, h * 0.90);
    } else {
      path
        ..moveTo(0, h * 0.85)
        ..lineTo(w * 0.20, h * 0.15)
        ..lineTo(w * 0.50, h * 0.55)
        ..lineTo(w * 0.80, h * 0.55)
        ..lineTo(w, h * 0.90);
    }
    canvas.drawPath(path, strokePaint);
    final fillPath =
        Path.from(path)
          ..lineTo(w, h)
          ..lineTo(0, h)
          ..close();
    canvas.drawPath(fillPath, fillPaint);
  }

  @override
  bool shouldRepaint(covariant MiniDspCurvePainter oldDelegate) =>
      oldDelegate.color != color ||
      oldDelegate.modeIndex != modeIndex ||
      oldDelegate.isLightMode != isLightMode;
}

String _compactPunchInLabel(PunchInFxKind kind) => switch (kind) {
  PunchInFxKind.stutter16 => 'Stutter 16',
  PunchInFxKind.stutter32 => 'Stutter 32',
  PunchInFxKind.djFilterLp => 'Filter LP',
  PunchInFxKind.djFilterHp => 'Filter HP',
  PunchInFxKind.rhythmicGate => 'Trance Gate',
  _ => kind.label,
};

class _PunchInFxPadTile extends StatelessWidget {
  const _PunchInFxPadTile({
    required this.fx,
    required this.isHeld,
    required this.controller,
  });

  final PunchInFxKind fx;
  final bool isHeld;
  final TonaStudioController controller;

  @override
  Widget build(BuildContext context) {
    final padLabel = _compactPunchInLabel(fx);
    final studioTheme = _resolveLiveArrangerTheme(context, controller);
    final isLightTheme =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final effectiveFxColor =
        (isLightTheme && fx.color.computeLuminance() > 0.22)
            ? Color.lerp(fx.color, const Color(0xFF0F172A), 0.58)!
            : fx.color;
    return Tooltip(
      message: '${fx.label} (${fx.subtitle})',
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 3.0),
        decoration: BoxDecoration(
          color:
              isHeld
                  ? effectiveFxColor.withValues(
                    alpha: isLightTheme ? 0.16 : 0.28,
                  )
                  : studioTheme.card,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(
            color: isHeld ? effectiveFxColor : studioTheme.divider,
            width: 0.8,
          ),
        ),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: <Widget>[
            Expanded(
              child: Listener(
                key: Key('punch_in_pad_${fx.wireValue}'),
                behavior: HitTestBehavior.opaque,
                onPointerDown:
                    (_) => controller.triggerPunchInFx(
                      fx,
                      active: true,
                      intensity: controller.punchInIntensity,
                    ),
                onPointerUp:
                    (_) => controller.triggerPunchInFx(
                      fx,
                      active: false,
                      intensity: controller.punchInIntensity,
                    ),
                onPointerCancel:
                    (_) => controller.triggerPunchInFx(
                      fx,
                      active: false,
                      intensity: controller.punchInIntensity,
                    ),
                child: Row(
                  mainAxisAlignment: MainAxisAlignment.center,
                  children: <Widget>[
                    TonaSvgIcon(
                      fx.icon,
                      size: 12.0,
                      color:
                          isHeld ? effectiveFxColor : studioTheme.secondaryText,
                    ),
                    const SizedBox(width: 2.0),
                    Flexible(
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: controller.clearActivePunchInFx,
                        child: Container(
                          key: Key('punch_in_pad_label_badge_${fx.wireValue}'),
                          height: 16.0,
                          padding: const EdgeInsets.symmetric(horizontal: 4.0),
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
                              padLabel,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                letterSpacing:
                                    padLabel.length >= 10 ? -0.35 : 0.0,
                                fontWeight:
                                    isHeld ? FontWeight.w700 : FontWeight.w600,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: studioTheme.primaryText,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
            Tooltip(
              message:
                  'Bake ${fx.label} at Bar ${formatLiveBarPosition(controller.telemetryNotifier.value.currentBeat, beatsPerBar: controller.live.beatsPerBar)}',
              child: InkWell(
                key: Key('bake_punch_in_${fx.wireValue}'),
                onTap: () => controller.bakePunchInFx(fx),
                borderRadius: BorderRadius.circular(5.0),
                child: Container(
                  width: 16.0,
                  height: 16.0,
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                    color:
                        isHeld
                            ? effectiveFxColor.withValues(
                              alpha: isLightTheme ? 0.16 : 0.22,
                            )
                            : Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(
                      color:
                          isHeld
                              ? effectiveFxColor.withValues(alpha: 0.65)
                              : studioTheme.divider,
                      width: 0.8,
                    ),
                  ),
                  child: TonaSvgIcon(
                    TonaIcon.download,
                    size: 10.0,
                    color:
                        isHeld ? effectiveFxColor : studioTheme.secondaryText,
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _SmallIconButton extends StatelessWidget {
  const _SmallIconButton({
    required this.label,
    required this.onTap,
    this.tonaIcon,
    this.height = 24.0,
    super.key,
  });
  final String label;
  final VoidCallback onTap;
  final TonaIcon? tonaIcon;
  final double height;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) {
      final studioTheme = StudioThemeScope.resolveEffective(context);
      final fgColor = studioTheme.secondaryText;
      return MouseRegion(
        cursor: SystemMouseCursors.click,
        child: Material(
          color: Colors.transparent,
          child: InkWell(
            mouseCursor: SystemMouseCursors.click,
            onTap: onTap,
            borderRadius: BorderRadius.circular(5.0),
            hoverColor: studioTheme.secondaryText.withValues(alpha: 0.12),
            child: Container(
              key: Key('small_icon_btn_box_$label'),
              height: height,
              padding: const EdgeInsets.symmetric(horizontal: 4.5),
              decoration: BoxDecoration(
                color: studioTheme.interactiveSurface,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: studioTheme.divider, width: 0.8),
              ),
              child: Center(
                widthFactor: 1.0,
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    if (tonaIcon != null) ...<Widget>[
                      TonaSvgIcon(tonaIcon!, size: 11.5, color: fgColor),
                      const SizedBox(width: 1.5),
                    ],
                    Text(
                      label,
                      style: TextStyle(
                        fontSize: 10.0,
                        fontWeight: FontWeight.w600,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                        color: fgColor,
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      );
    },
  );
}
