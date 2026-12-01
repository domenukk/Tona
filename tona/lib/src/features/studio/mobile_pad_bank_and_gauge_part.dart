part of 'mobile_pad_performance_view.dart';

/// Categorizes each pad in Bank A / Bank B into a bespoke animated vector illustration.
enum PadInstrumentArtKind {
  kickSubwoofer,
  snareSticksAndWires,
  handClapBurst,
  rimCrossStick,
  closedHiHat,
  openHiHatSizzle,
  pedalHiHatClamp,
  crashCymbalRays,
  tomLowFloor,
  tomMidRack,
  tomHighCompact,
  rideCymbalBell,
  subBassWaveCore,
  chordTriadVoicing,
  chordNinthVoicing,
  vocalCondenserMic,
  acid303FilterWave,
  riserSweepUp,
  dropSweepDown,
  shakerGrains,
  tambourineJingles,
  cowbellPrism,
  claveWoodBars,
  laserZapBolt,
}

PadInstrumentArtKind _resolvePadArtKind(String padName) {
  final lower = padName.toLowerCase();
  if (lower.contains('kick') ||
      lower.contains('sub boom') ||
      lower.contains('808 sub')) {
    return PadInstrumentArtKind.kickSubwoofer;
  }
  if (lower.contains('snare')) return PadInstrumentArtKind.snareSticksAndWires;
  if (lower.contains('clap')) return PadInstrumentArtKind.handClapBurst;
  if (lower.contains('rim')) return PadInstrumentArtKind.rimCrossStick;
  if (lower.contains('chat')) return PadInstrumentArtKind.closedHiHat;
  if (lower.contains('ohat')) return PadInstrumentArtKind.openHiHatSizzle;
  if (lower.contains('pedal')) return PadInstrumentArtKind.pedalHiHatClamp;
  if (lower.contains('crash')) return PadInstrumentArtKind.crashCymbalRays;
  if (lower.contains('tom low') || lower.contains('conga lo')) {
    return PadInstrumentArtKind.tomLowFloor;
  }
  if (lower.contains('tom mid') || lower.contains('conga hi')) {
    return PadInstrumentArtKind.tomMidRack;
  }
  if (lower.contains('tom hi') || lower.contains('bongo')) {
    return PadInstrumentArtKind.tomHighCompact;
  }
  if (lower.contains('ride')) return PadInstrumentArtKind.rideCymbalBell;
  if (lower.contains('sub') || lower.contains('sine')) {
    return PadInstrumentArtKind.subBassWaveCore;
  }
  if (lower.contains('chord 1') || lower.contains('pluck')) {
    return PadInstrumentArtKind.chordTriadVoicing;
  }
  if (lower.contains('chord 2') || lower.contains('stab')) {
    return PadInstrumentArtKind.chordNinthVoicing;
  }
  if (lower.contains('vocal') || lower.contains('vox')) {
    return PadInstrumentArtKind.vocalCondenserMic;
  }
  if (lower.contains('acid')) return PadInstrumentArtKind.acid303FilterWave;
  if (lower.contains('rise')) return PadInstrumentArtKind.riserSweepUp;
  if (lower.contains('drop')) return PadInstrumentArtKind.dropSweepDown;
  if (lower.contains('shaker') || lower.contains('noise')) {
    return PadInstrumentArtKind.shakerGrains;
  }
  if (lower.contains('tambourine')) {
    return PadInstrumentArtKind.tambourineJingles;
  }
  if (lower.contains('cowbell')) return PadInstrumentArtKind.cowbellPrism;
  if (lower.contains('clave')) return PadInstrumentArtKind.claveWoodBars;
  return PadInstrumentArtKind.laserZapBolt;
}

/// Bespoke, multi-layer animated vector instrument illustration for a performance pad.
class AnimatedPadInstrumentArtwork extends StatefulWidget {
  const AnimatedPadInstrumentArtwork({
    super.key,
    required this.pad,
    required this.isTriggered,
    required this.triggerCount,
    required this.beatPhase,
    this.colorOverride,
    this.isLightMode = false,
    this.size = 42.0,
  });

  final PerformancePadData pad;
  final bool isTriggered;
  final int triggerCount;
  final double beatPhase;
  final Color? colorOverride;
  final bool isLightMode;
  final double size;

  @override
  State<AnimatedPadInstrumentArtwork> createState() =>
      _AnimatedPadInstrumentArtworkState();
}

class _AnimatedPadInstrumentArtworkState
    extends State<AnimatedPadInstrumentArtwork>
    with SingleTickerProviderStateMixin {
  late final AnimationController _hitController;

  @override
  void initState() {
    super.initState();
    _hitController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 520),
    );
    if (widget.isTriggered) _hitController.forward(from: 0.0);
  }

  @override
  void didUpdateWidget(covariant AnimatedPadInstrumentArtwork oldWidget) {
    super.didUpdateWidget(oldWidget);
    if ((widget.isTriggered && !oldWidget.isTriggered) ||
        widget.triggerCount != oldWidget.triggerCount) {
      _hitController.forward(from: 0.0);
    }
  }

  @override
  void dispose() {
    _hitController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final kind = _resolvePadArtKind(widget.pad.name);
    return AnimatedBuilder(
      animation: _hitController,
      builder: (BuildContext context, Widget? _) {
        final t = _hitController.value;
        final hitImpulse =
            (t > 0.0 && t < 1.0)
                ? math.sin(t * math.pi * 3.0) * math.exp(-t * 3.2)
                : (widget.isTriggered ? 0.85 : 0.0);
        final idlePhase = (widget.beatPhase + widget.pad.index * 0.137) % 1.0;
        final beatOsc = math.sin(idlePhase * math.pi * 2.0) * 0.28;
        final impulse = hitImpulse != 0.0 ? hitImpulse : beatOsc;
        final scale = 1.0 + 0.16 * hitImpulse.abs() + 0.04 * beatOsc.abs();
        return Transform.scale(
          scale: scale,
          child: CustomPaint(
            size: Size(widget.size, widget.size),
            painter: _PadVectorArtworkPainter(
              kind: kind,
              color: widget.colorOverride ?? widget.pad.color,
              isLightMode: widget.isLightMode,
              isTriggered: widget.isTriggered,
              impulse: impulse,
              idlePhase: idlePhase,
            ),
          ),
        );
      },
    );
  }
}

typedef _MiniMacroArcGaugePainter = MiniMacroArcGaugePainter;

class MiniMacroArcGaugePainter extends CustomPainter {
  const MiniMacroArcGaugePainter({
    required this.normValue,
    required this.accentColor,
    this.trackColor = const Color(0xFF090C12),
    this.needleColor = const Color(0xE6FFFFFF),
    this.isLightMode = false,
  });

  final double normValue;
  final Color accentColor;
  final Color trackColor;
  final Color needleColor;
  final bool isLightMode;

  Color get effectiveAccentColor =>
      ((isLightMode || trackColor.computeLuminance() > 0.45) &&
              accentColor.computeLuminance() > 0.35)
          ? Color.lerp(accentColor, const Color(0xFF0F172A), 0.38)!
          : accentColor;

  Color get effectiveTrackColor =>
      (isLightMode && trackColor.computeLuminance() < 0.25)
          ? const Color(0xFFCBD5E1)
          : trackColor;

  Color get effectiveNeedleColor =>
      (isLightMode && needleColor.computeLuminance() > 0.50)
          ? const Color(0xFF0F172A)
          : needleColor;

  @override
  void paint(Canvas canvas, Size size) {
    final center = Offset(size.width * 0.5, size.height * 0.5);
    final radius = (math.min(size.width, size.height) * 0.5) - 2.2;
    const startAngle = math.pi * 0.75;
    const sweepTotal = math.pi * 1.5;

    final trackPaint =
        Paint()
          ..color = effectiveTrackColor
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2.6
          ..strokeCap = StrokeCap.round
          ..isAntiAlias = true;
    canvas.drawArc(
      Rect.fromCircle(center: center, radius: radius),
      startAngle,
      sweepTotal,
      false,
      trackPaint,
    );

    final activeSweep = sweepTotal * normValue.clamp(0.04, 1.0);
    final arcPaint =
        Paint()
          ..color = effectiveAccentColor
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2.6
          ..strokeCap = StrokeCap.round
          ..isAntiAlias = true;
    canvas.drawArc(
      Rect.fromCircle(center: center, radius: radius),
      startAngle,
      activeSweep,
      false,
      arcPaint,
    );

    final needleAngle = startAngle + activeSweep;
    final tip = Offset(
      center.dx + (radius - 1.5) * math.cos(needleAngle),
      center.dy + (radius - 1.5) * math.sin(needleAngle),
    );
    canvas.drawLine(
      center,
      tip,
      Paint()
        ..color = effectiveNeedleColor
        ..strokeWidth = 1.5
        ..strokeCap = StrokeCap.round
        ..isAntiAlias = true,
    );
  }

  @override
  bool shouldRepaint(covariant MiniMacroArcGaugePainter oldDelegate) =>
      (oldDelegate.normValue - normValue).abs() > 1e-3 ||
      oldDelegate.accentColor != accentColor ||
      oldDelegate.trackColor != trackColor ||
      oldDelegate.needleColor != needleColor ||
      oldDelegate.isLightMode != isLightMode;
}

extension _MobilePadBankAndRollHeaderExt on _MobilePadPerformanceViewState {
  static const double _kHeaderMinTouchSize = 40.0;

  Widget _buildPerformanceHeader() {
    return SizedBox(
      height: _kHeaderMinTouchSize,
      child: Row(
        children: <Widget>[
          Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              _buildBankPill(
                'Bank A',
                const Key('mobile_pad_bank_a'),
                _activeBankIndex == 0,
                () {
                  _refreshPadState(() {
                    _cancelAllPadRolls();
                    _activeBankIndex = 0;
                  });
                },
              ),
              const SizedBox(width: 2),
              _buildBankPill(
                'Bank B',
                const Key('mobile_pad_bank_b'),
                _activeBankIndex == 1,
                () {
                  _refreshPadState(() {
                    _cancelAllPadRolls();
                    _activeBankIndex = 1;
                  });
                },
              ),
            ],
          ),
          const SizedBox(width: 4),
          Expanded(
            child: Align(
              alignment: Alignment.centerRight,
              child: ShaderMask(
                shaderCallback:
                    (Rect bounds) => const LinearGradient(
                      stops: <double>[0.0, 0.9, 1.0],
                      colors: <Color>[
                        Colors.white,
                        Colors.white,
                        Colors.transparent,
                      ],
                    ).createShader(bounds),
                blendMode: BlendMode.dstIn,
                child: SingleChildScrollView(
                  key: const Key('mobile_pad_roll_rates_scroll'),
                  scrollDirection: Axis.horizontal,
                  padding: const EdgeInsets.only(right: 10.0),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: () {
                          _refreshPadState(() {
                            _rollRate = NoteRepeatDivision.off;
                            for (final t in _padRollTimers.values) {
                              t.cancel();
                            }
                            _padRollTimers.clear();
                          });
                        },
                        child: Container(
                          key: const Key('mobile_pad_roll_icon_badge'),
                          width: 16.0,
                          height: _kHeaderMinTouchSize,
                          alignment: Alignment.center,
                          child: TonaAnimatedSvgIcon(
                            TonaIcon.fxStutter,
                            size: 13,
                            color:
                                _rollRate == NoteRepeatDivision.off
                                    ? _studioTheme.secondaryText
                                    : ((_studioTheme.mode ==
                                                StudioThemeMode.abletonLight ||
                                            _studioTheme.background
                                                    .computeLuminance() >
                                                0.45)
                                        ? const Color(0xFFB45309)
                                        : AppConstants.accentAmber),
                            active: _rollRate != NoteRepeatDivision.off,
                            pulseTrigger: _rollRate.index,
                          ),
                        ),
                      ),
                      ...RollRepeatRate.values.take(6).map((
                        RollRepeatRate rate,
                      ) {
                        final isSelected = _rollRate == rate;
                        final isOffRate = rate == RollRepeatRate.off;
                        final isLitAmber = isSelected && !isOffRate;
                        final isLightMode =
                            _studioTheme.mode == StudioThemeMode.abletonLight ||
                            _studioTheme.background.computeLuminance() > 0.45;
                        final activeAmber =
                            isLightMode
                                ? const Color(0xFFB45309)
                                : AppConstants.accentAmber;
                        final selectedFg =
                            isLightMode ? Colors.white : Colors.black;
                        return KeyedSubtree(
                          key:
                              rate == RollRepeatRate.rate1_16
                                  ? const Key('mobile_pad_roll_sixteenth')
                                  : null,
                          child: GestureDetector(
                            key: Key('mobile_pad_roll_${rate.name}'),
                            behavior: HitTestBehavior.opaque,
                            onTap: _bindTapWithDoubleTap(
                              'pad_roll_${rate.name}',
                              onTap: () {
                                _refreshPadState(() {
                                  _rollRate = rate;
                                  if (rate == NoteRepeatDivision.off) {
                                    for (final t in _padRollTimers.values) {
                                      t.cancel();
                                    }
                                    _padRollTimers.clear();
                                  }
                                });
                              },
                              onDoubleTap: () {
                                _refreshPadState(() {
                                  _rollRate = NoteRepeatDivision.off;
                                  for (final t in _padRollTimers.values) {
                                    t.cancel();
                                  }
                                  _padRollTimers.clear();
                                });
                              },
                            ),
                            child: ConstrainedBox(
                              constraints: const BoxConstraints(
                                minWidth: _kHeaderMinTouchSize,
                                minHeight: _kHeaderMinTouchSize,
                              ),
                              child: Center(
                                widthFactor: 1.0,
                                child: Container(
                                  key: Key(
                                    'mobile_pad_roll_badge_${rate.name}',
                                  ),
                                  height: 28.0,
                                  constraints: const BoxConstraints(
                                    minWidth: 32.0,
                                  ),
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 5.0,
                                  ),
                                  decoration: BoxDecoration(
                                    color:
                                        isLitAmber
                                            ? activeAmber
                                            : (isSelected
                                                ? _studioTheme
                                                    .interactiveSurface
                                                : _studioTheme.card),
                                    borderRadius: BorderRadius.circular(5.0),
                                  ),
                                  child: Center(
                                    widthFactor: 1.0,
                                    child:
                                        isOffRate
                                            ? TonaSvgIcon(
                                              TonaIcon.close,
                                              size: 10.5,
                                              color:
                                                  isSelected
                                                      ? _studioTheme.primaryText
                                                      : _studioTheme
                                                          .secondaryText,
                                            )
                                            : Text(
                                              rate.label,
                                              style: TextStyle(
                                                fontFamily:
                                                    AppConstants.monoFontFamily,
                                                fontSize: 10.0,
                                                height: 1.0,
                                                letterSpacing: -0.35,
                                                fontWeight: FontWeight.w800,
                                                fontFeatures: const <
                                                  FontFeature
                                                >[FontFeature.tabularFigures()],
                                                color:
                                                    isLitAmber
                                                        ? selectedFg
                                                        : _studioTheme
                                                            .secondaryText,
                                              ),
                                            ),
                                  ),
                                ),
                              ),
                            ),
                          ),
                        );
                      }),
                    ],
                  ),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildBankPill(
    String fullLabel,
    Key key,
    bool isSelected,
    VoidCallback onTap,
  ) {
    final isNarrowPhone = MediaQuery.sizeOf(context).width < 430.0;
    final isLightMode =
        _studioTheme.mode == StudioThemeMode.abletonLight ||
        _studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final selectedFg = isLightMode ? Colors.white : Colors.black;
    return GestureDetector(
      key: key,
      behavior: HitTestBehavior.opaque,
      onTap: _bindTapWithDoubleTap(
        'pad_bank_$fullLabel',
        onTap: onTap,
        onDoubleTap: () {
          _refreshPadState(() {
            _cancelAllPadRolls();
            _activeBankIndex = 0;
          });
        },
      ),
      child: ConstrainedBox(
        constraints: const BoxConstraints(
          minWidth: _kHeaderMinTouchSize,
          minHeight: _kHeaderMinTouchSize,
        ),
        child: Center(
          widthFactor: 1.0,
          child: Container(
            key: Key(
              'mobile_pad_bank_badge_${fullLabel.toLowerCase().replaceAll(" ", "_")}',
            ),
            height: 28.0,
            padding: EdgeInsets.symmetric(
              horizontal: isNarrowPhone ? 5.0 : 6.0,
            ),
            decoration: BoxDecoration(
              color: isSelected ? activeCyan : _studioTheme.interactiveSurface,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Center(
              widthFactor: 1.0,
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  if (!isNarrowPhone) ...<Widget>[
                    TonaAnimatedSvgIcon(
                      TonaIcon.grid,
                      size: 12.0,
                      color:
                          isSelected ? selectedFg : _studioTheme.secondaryText,
                      active: isSelected,
                    ),
                    const SizedBox(width: 4),
                  ],
                  Text(
                    fullLabel,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      letterSpacing: isNarrowPhone ? -0.35 : 0.0,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      fontWeight: FontWeight.w800,
                      color:
                          isSelected ? selectedFg : _studioTheme.secondaryText,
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
