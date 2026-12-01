part of 'mobile_pad_performance_view.dart';

typedef _PadVectorArtworkPainter = PadVectorArtworkPainter;

class PadVectorArtworkPainter extends CustomPainter {
  const PadVectorArtworkPainter({
    required this.kind,
    required this.color,
    required this.isTriggered,
    required this.impulse,
    required this.idlePhase,
    this.isLightMode = false,
  });

  final PadInstrumentArtKind kind;
  final Color color;
  final bool isTriggered;
  final double impulse;
  final double idlePhase;
  final bool isLightMode;

  bool get _isDarkTriggeredFill => color.computeLuminance() < 0.38;

  Color get effectivePrimaryColor =>
      isTriggered
          ? (_isDarkTriggeredFill ? Colors.white : const Color(0xFF090D16))
          : ((isLightMode && color.computeLuminance() > 0.35)
              ? Color.lerp(color, const Color(0xFF0F172A), 0.38)!
              : color);

  Color get effectiveAccentColor =>
      isTriggered
          ? (_isDarkTriggeredFill
              ? const Color(0xFFE2E8F0)
              : const Color(0xFF1E293B))
          : Color.lerp(
            color,
            isLightMode ? const Color(0xFF0F172A) : Colors.white,
            isLightMode ? 0.35 : 0.46,
          )!;

  Color get effectiveSoftGlowColor =>
      isTriggered
          ? (_isDarkTriggeredFill
              ? Colors.white.withValues(alpha: 0.20)
              : Colors.black.withValues(alpha: 0.16))
          : color.withValues(alpha: 0.16);

  @override
  void paint(Canvas canvas, Size size) {
    final s = size.width / 48.0;
    canvas.save();
    canvas.scale(s, s);

    final primary = effectivePrimaryColor;
    final accent = effectiveAccentColor;
    final softGlow = effectiveSoftGlowColor;

    final strokeMain =
        Paint()
          ..color = primary
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2.0
          ..strokeCap = StrokeCap.round
          ..strokeJoin = StrokeJoin.round
          ..isAntiAlias = true;

    final strokeAccent =
        Paint()
          ..color = accent
          ..style = PaintingStyle.stroke
          ..strokeWidth = 1.55
          ..strokeCap = StrokeCap.round
          ..strokeJoin = StrokeJoin.round
          ..isAntiAlias = true;

    final fillGlow =
        Paint()
          ..color = softGlow
          ..style = PaintingStyle.fill
          ..isAntiAlias = true;

    final fillMain =
        Paint()
          ..color = primary
          ..style = PaintingStyle.fill
          ..isAntiAlias = true;

    final fillAccent =
        Paint()
          ..color = accent
          ..style = PaintingStyle.fill
          ..isAntiAlias = true;

    switch (kind) {
      case PadInstrumentArtKind.kickSubwoofer:
        _paintKickDrumWithPedal(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillMain,
          fillAccent,
        );
      case PadInstrumentArtKind.snareSticksAndWires:
        _paintSnareSticksAndWires(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillMain,
          fillAccent,
        );
      case PadInstrumentArtKind.handClapBurst:
        _paintHandClapBurst(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillAccent,
        );
      case PadInstrumentArtKind.rimCrossStick:
        _paintRimCrossStick(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillMain,
          fillAccent,
        );
      case PadInstrumentArtKind.closedHiHat:
        _paintHiHat(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillAccent,
          gap: 1.4,
          showSizzle: false,
          showPedal: false,
        );
      case PadInstrumentArtKind.openHiHatSizzle:
        _paintHiHat(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillAccent,
          gap: 4.8 + 1.8 * impulse.abs(),
          showSizzle: true,
          showPedal: false,
        );
      case PadInstrumentArtKind.pedalHiHatClamp:
        _paintHiHat(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillAccent,
          gap: 2.2,
          showSizzle: false,
          showPedal: true,
        );
      case PadInstrumentArtKind.crashCymbalRays:
        _paintCrashCymbal(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillAccent,
        );
      case PadInstrumentArtKind.tomLowFloor:
        _paintTomDrum(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillAccent,
          widthRadius: 14.0,
          shellHeight: 14.5,
          hasFloorLegs: true,
          isHighCompact: false,
        );
      case PadInstrumentArtKind.tomMidRack:
        _paintTomDrum(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillAccent,
          widthRadius: 12.2,
          shellHeight: 11.0,
          hasFloorLegs: false,
          isHighCompact: false,
        );
      case PadInstrumentArtKind.tomHighCompact:
        _paintTomDrum(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillAccent,
          widthRadius: 10.2,
          shellHeight: 8.5,
          hasFloorLegs: false,
          isHighCompact: true,
        );
      case PadInstrumentArtKind.rideCymbalBell:
        _paintRideCymbal(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillAccent,
        );
      case PadInstrumentArtKind.subBassWaveCore:
        _paintSubBassWaveCore(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillAccent,
        );
      case PadInstrumentArtKind.chordTriadVoicing:
        _paintChordKeys(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillMain,
          fillAccent,
          activeWhiteKeys: const <int>[0, 2, 4],
          arcCount: 2,
        );
      case PadInstrumentArtKind.chordNinthVoicing:
        _paintChordKeys(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillMain,
          fillAccent,
          activeWhiteKeys: const <int>[0, 2, 4, 6],
          arcCount: 3,
        );
      case PadInstrumentArtKind.vocalCondenserMic:
        _paintVocalCondenserMic(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillAccent,
        );
      case PadInstrumentArtKind.acid303FilterWave:
        _paintAcid303Wave(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillAccent,
        );
      case PadInstrumentArtKind.riserSweepUp:
        _paintSweepArrow(canvas, strokeMain, strokeAccent, fillGlow, up: true);
      case PadInstrumentArtKind.dropSweepDown:
        _paintSweepArrow(canvas, strokeMain, strokeAccent, fillGlow, up: false);
      case PadInstrumentArtKind.shakerGrains:
        _paintShakerGrains(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillAccent,
        );
      case PadInstrumentArtKind.tambourineJingles:
        _paintTambourine(
          canvas,
          strokeMain,
          strokeAccent,
          fillGlow,
          fillAccent,
        );
      case PadInstrumentArtKind.cowbellPrism:
        _paintCowbell(canvas, strokeMain, strokeAccent, fillGlow, fillAccent);
      case PadInstrumentArtKind.claveWoodBars:
        _paintClaveBars(canvas, strokeMain, strokeAccent, fillGlow, fillAccent);
      case PadInstrumentArtKind.laserZapBolt:
        _paintLaserZap(canvas, strokeMain, strokeAccent, fillGlow, fillAccent);
    }

    canvas.restore();
  }

  /// Acoustic Bass Drum + Foot-Pedal Felt Beater + Spurs + Resonant Port.
  void _paintKickDrumWithPedal(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow,
    Paint fillMain,
    Paint fillAccent,
  ) {
    const center = Offset(24, 21.5);
    final kick = 1.6 * impulse.abs();
    // Angled bass drum spurs (stabilizer legs)
    canvas.drawLine(
      const Offset(11.5, 33.5),
      const Offset(7.5, 40.0),
      strokeMain,
    );
    canvas.drawLine(
      const Offset(36.5, 33.5),
      const Offset(40.5, 40.0),
      strokeMain,
    );
    // Outer bass drum hoop + resonant head
    canvas.drawCircle(center, 15.2 + kick * 0.4, fillGlow);
    canvas.drawCircle(center, 15.2, strokeMain);
    canvas.drawCircle(center, 12.2, strokeAccent);
    // 6 perimeter tension lugs on outer hoop
    for (int i = 0; i < 6; i++) {
      final a = i * (math.pi / 3.0) - math.pi / 6.0;
      canvas.drawCircle(
        Offset(center.dx + 15.2 * math.cos(a), center.dy + 15.2 * math.sin(a)),
        1.35,
        fillMain,
      );
    }
    // Off-center acoustic port hole
    canvas.drawCircle(const Offset(30.2, 25.5), 2.7, strokeAccent);
    // Center felt beater impact pad + vertical pedal shaft & footboard
    final beaterY = 22.0 - kick * 1.1;
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromCenter(center: Offset(24.0, beaterY), width: 6.2, height: 5.0),
        const Radius.circular(2.0),
      ),
      fillAccent,
    );
    canvas.drawLine(
      Offset(24.0, beaterY + 2.5),
      const Offset(24.0, 39.5),
      strokeAccent,
    );
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        const Rect.fromLTWH(18.5, 38.5, 11.0, 2.8),
        const Radius.circular(1.2),
      ),
      fillMain,
    );
  }

  /// Angled 3D Snare Drum Shell + Tension Rods + Crossed Drumsticks.
  void _paintSnareSticksAndWires(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow,
    Paint fillMain,
    Paint fillAccent,
  ) {
    final stickShift = 2.0 * impulse;
    // Crossed drumsticks striking batter head
    canvas.drawLine(
      Offset(9.5, 7.5 + stickShift),
      Offset(28.5, 18.0 - stickShift),
      strokeAccent,
    );
    canvas.drawCircle(Offset(28.5, 18.0 - stickShift), 1.6, fillAccent);
    canvas.drawLine(
      Offset(38.5, 7.5 - stickShift),
      Offset(19.5, 18.0 + stickShift),
      strokeAccent,
    );
    canvas.drawCircle(Offset(19.5, 18.0 + stickShift), 1.6, fillAccent);

    // Cylindrical snare shell with top & bottom counter-hoops
    const topOval = Rect.fromLTWH(8.5, 17.5, 31.0, 7.2);
    const botOval = Rect.fromLTWH(8.5, 29.5, 31.0, 7.2);
    final shellPath =
        Path()
          ..moveTo(8.5, 21.1)
          ..lineTo(8.5, 33.1)
          ..arcTo(botOval, math.pi, -math.pi, false)
          ..lineTo(39.5, 21.1)
          ..close();
    canvas.drawPath(shellPath, fillGlow);
    canvas.drawLine(
      const Offset(8.5, 21.1),
      const Offset(8.5, 33.1),
      strokeMain,
    );
    canvas.drawLine(
      const Offset(39.5, 21.1),
      const Offset(39.5, 33.1),
      strokeMain,
    );
    canvas.drawArc(botOval, 0.0, math.pi, false, strokeMain);
    canvas.drawOval(topOval, strokeMain);
    // Vertical tension rods + snare strainer throw-off
    for (final x in const <double>[14.0, 20.5, 27.5, 34.0]) {
      canvas.drawLine(Offset(x, 24.2), Offset(x, 35.2), strokeAccent);
    }
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        const Rect.fromLTWH(6.3, 25.0, 2.2, 5.5),
        const Radius.circular(1.0),
      ),
      fillMain,
    );
  }

  /// Articulated Clapping Hands Silhouette + Transient Acoustic Burst.
  void _paintHandClapBurst(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow,
    Paint fillAccent,
  ) {
    final spread = 1.4 * impulse.abs();
    canvas.drawCircle(const Offset(24, 24), 14.5 + spread * 0.5, fillGlow);
    // Left angled hand (palm + thumb + fingers)
    final leftHand =
        Path()
          ..moveTo(12.5 - spread, 37.5)
          ..lineTo(10.5 - spread, 27.5)
          ..quadraticBezierTo(10.2 - spread, 22.0, 14.0 - spread * 0.6, 21.5)
          ..lineTo(15.5 - spread * 0.5, 25.0)
          ..lineTo(17.5 - spread * 0.4, 15.5)
          ..quadraticBezierTo(20.5, 13.5, 22.2, 16.5)
          ..lineTo(22.8, 34.0)
          ..quadraticBezierTo(18.0, 38.5, 12.5 - spread, 37.5)
          ..close();
    // Right angled clapping hand
    final rightHand =
        Path()
          ..moveTo(35.5 + spread, 37.5)
          ..lineTo(37.5 + spread, 27.5)
          ..quadraticBezierTo(37.8 + spread, 22.0, 34.0 + spread * 0.6, 21.5)
          ..lineTo(32.5 + spread * 0.5, 25.0)
          ..lineTo(30.5 + spread * 0.4, 15.5)
          ..quadraticBezierTo(27.5, 13.5, 25.8, 16.5)
          ..lineTo(25.2, 34.0)
          ..quadraticBezierTo(30.0, 38.5, 35.5 + spread, 37.5)
          ..close();
    canvas.drawPath(leftHand, strokeMain);
    canvas.drawPath(rightHand, strokeMain);
    // Crisp 3-ray transient burst above meeting fingertips
    for (final ang in const <double>[-2.15, -math.pi / 2.0, -0.99]) {
      canvas.drawLine(
        Offset(24.0 + 5.0 * math.cos(ang), 13.5 + 5.0 * math.sin(ang)),
        Offset(
          24.0 + (9.2 + spread) * math.cos(ang),
          13.5 + (9.2 + spread) * math.sin(ang),
        ),
        strokeAccent,
      );
    }
    canvas.drawCircle(const Offset(24.0, 12.0), 1.5, fillAccent);
  }

  void _paintRimCrossStick(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow,
    Paint fillMain,
    Paint fillAccent,
  ) {
    const center = Offset(24, 26);
    canvas.drawOval(const Rect.fromLTWH(7.5, 15.5, 33, 21), fillGlow);
    canvas.drawOval(const Rect.fromLTWH(7.5, 15.5, 33, 21), strokeMain);
    canvas.drawOval(const Rect.fromLTWH(11.0, 18.5, 26, 15), strokeAccent);
    for (int i = 0; i < 6; i++) {
      final ang = i * (math.pi / 3.0);
      canvas.drawCircle(
        Offset(
          center.dx + 16.5 * math.cos(ang),
          center.dy + 10.5 * math.sin(ang),
        ),
        1.4,
        fillMain,
      );
    }
    final tilt = 1.6 * impulse;
    final stickPaint =
        Paint()
          ..color = strokeAccent.color
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2.4
          ..strokeCap = StrokeCap.round
          ..isAntiAlias = true;
    canvas.drawLine(
      Offset(9.5, 33.0 + tilt),
      Offset(38.0, 13.0 - tilt),
      stickPaint,
    );
    const spark = Offset(33.0, 16.5);
    canvas.drawCircle(spark, 2.2 + impulse.abs(), fillAccent);
    for (int i = 0; i < 4; i++) {
      final a = i * (math.pi / 2.0) + 0.4;
      canvas.drawLine(
        Offset(spark.dx + 3.0 * math.cos(a), spark.dy + 3.0 * math.sin(a)),
        Offset(spark.dx + 5.8 * math.cos(a), spark.dy + 5.8 * math.sin(a)),
        strokeAccent,
      );
    }
  }

  /// Wide, Low-Profile Lathed Hi-Hat Cymbal Pair + Clutch Nut + Stand Rod.
  void _paintHiHat(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow,
    Paint fillAccent, {
    required double gap,
    required bool showSizzle,
    required bool showPedal,
  }) {
    // Stand pull-rod & bottom stand tube
    canvas.drawLine(
      const Offset(24, 7.5),
      const Offset(24, 15.5),
      strokeAccent,
    );
    canvas.drawLine(
      const Offset(24, 27.5),
      const Offset(24, 41.0),
      strokeAccent,
    );

    final topRimY = 21.0 - gap * 0.5;
    final botRimY = 22.8 + gap * 0.5;
    canvas.drawOval(
      Rect.fromCenter(
        center: const Offset(24, 22),
        width: 34,
        height: 11 + gap,
      ),
      fillGlow,
    );

    // Top cymbal: wide flat bow + low central bell + clutch nut
    final topCymbal =
        Path()
          ..moveTo(6.5, topRimY)
          ..quadraticBezierTo(15.0, topRimY - 1.3, 19.5, topRimY - 3.2)
          ..quadraticBezierTo(24.0, topRimY - 4.4, 28.5, topRimY - 3.2)
          ..quadraticBezierTo(33.0, topRimY - 1.3, 41.5, topRimY);
    canvas.drawPath(topCymbal, strokeMain);
    canvas.drawLine(Offset(6.5, topRimY), Offset(41.5, topRimY), strokeAccent);
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        Rect.fromCenter(
          center: Offset(24.0, topRimY - 4.8),
          width: 3.6,
          height: 2.2,
        ),
        const Radius.circular(0.8),
      ),
      fillAccent,
    );

    // Bottom cymbal: shallow inverted cup + crisp horizontal rim
    final botCymbal =
        Path()
          ..moveTo(6.5, botRimY)
          ..quadraticBezierTo(15.0, botRimY + 1.1, 19.5, botRimY + 2.6)
          ..quadraticBezierTo(24.0, botRimY + 3.5, 28.5, botRimY + 2.6)
          ..quadraticBezierTo(33.0, botRimY + 1.1, 41.5, botRimY);
    canvas.drawPath(botCymbal, strokeMain);
    canvas.drawLine(Offset(6.5, botRimY), Offset(41.5, botRimY), strokeAccent);

    if (showSizzle) {
      for (final sign in const <double>[-1.0, 1.0]) {
        final cx = 24.0 + sign * 19.5;
        canvas.drawArc(
          Rect.fromCircle(center: Offset(cx, 22.0), radius: 3.8),
          sign > 0 ? -0.85 : math.pi - 0.85,
          1.7,
          false,
          strokeAccent,
        );
      }
    }
    if (showPedal) {
      // Hinged hi-hat footboard & tripod legs
      canvas.drawLine(
        const Offset(24, 35.5),
        const Offset(17.5, 41.0),
        strokeAccent,
      );
      canvas.drawLine(
        const Offset(24, 35.5),
        const Offset(30.5, 41.0),
        strokeAccent,
      );
      final pedalBoard =
          Path()
            ..moveTo(24.0, 38.0)
            ..lineTo(35.5, 34.5)
            ..lineTo(36.5, 36.8)
            ..lineTo(24.0, 40.5)
            ..close();
      canvas.drawPath(pedalBoard, fillAccent);
    }
  }

  void _paintCrashCymbal(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow,
    Paint fillAccent,
  ) {
    // Angled cymbal boom stand post
    canvas.drawLine(const Offset(24, 26), const Offset(24, 41), strokeAccent);
    canvas.save();
    canvas.translate(24, 22.5);
    canvas.rotate(-0.24 + 0.14 * impulse);
    canvas.drawOval(
      Rect.fromCenter(center: Offset.zero, width: 35, height: 11.5),
      fillGlow,
    );
    canvas.drawOval(
      Rect.fromCenter(center: Offset.zero, width: 35, height: 11.5),
      strokeMain,
    );
    canvas.drawOval(
      Rect.fromCenter(center: Offset.zero, width: 22.5, height: 7.0),
      strokeAccent,
    );
    canvas.drawOval(
      Rect.fromCenter(center: const Offset(0, -1.0), width: 7.5, height: 3.4),
      fillAccent,
    );
    for (int i = 0; i < 6; i++) {
      final a = i * (math.pi / 3.0) + 0.3;
      canvas.drawLine(
        Offset(15.5 * math.cos(a), 7.2 * math.sin(a)),
        Offset(20.5 * math.cos(a), 11.2 * math.sin(a)),
        strokeAccent,
      );
    }
    canvas.restore();
  }

  /// 3D Cylindrical Tom Drum Shell with Hoops, Vertical Tension Lugs, & Floor Legs / Rack Mount.
  void _paintTomDrum(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow,
    Paint fillAccent, {
    required double widthRadius,
    required double shellHeight,
    required bool hasFloorLegs,
    required bool isHighCompact,
  }) {
    final left = 24.0 - widthRadius;
    final right = 24.0 + widthRadius;
    final width = widthRadius * 2.0;
    final headH = isHighCompact ? 5.6 : 6.6;
    final topY = 23.0 - shellHeight * 0.5;
    final botY = topY + shellHeight;
    final topOval = Rect.fromCenter(
      center: Offset(24.0, topY),
      width: width,
      height: headH,
    );
    final botOval = Rect.fromCenter(
      center: Offset(24.0, botY),
      width: width,
      height: headH,
    );

    final bodyPath =
        Path()
          ..moveTo(left, topY)
          ..lineTo(left, botY)
          ..arcTo(botOval, math.pi, -math.pi, false)
          ..lineTo(right, topY)
          ..close();
    canvas.drawPath(bodyPath, fillGlow);
    canvas.drawLine(Offset(left, topY), Offset(left, botY), strokeMain);
    canvas.drawLine(Offset(right, topY), Offset(right, botY), strokeMain);
    canvas.drawArc(botOval, 0.0, math.pi, false, strokeMain);
    canvas.drawOval(topOval, strokeMain);

    // Vertical tension rods along drum shell (instantly reads as a drum, never sushi!)
    final lugOffsets =
        isHighCompact
            ? const <double>[-0.52, 0.0, 0.52]
            : const <double>[-0.62, -0.20, 0.20, 0.62];
    for (final f in lugOffsets) {
      final lx = 24.0 + f * widthRadius;
      canvas.drawLine(
        Offset(lx, topY + headH * 0.45),
        Offset(lx, botY + headH * 0.25),
        strokeAccent,
      );
    }

    if (hasFloorLegs) {
      canvas.drawLine(
        Offset(left + 2.0, botY + 1.0),
        Offset(left - 1.5, botY + 7.5),
        strokeMain,
      );
      canvas.drawLine(
        Offset(right - 2.0, botY + 1.0),
        Offset(right + 1.5, botY + 7.5),
        strokeMain,
      );
      canvas.drawLine(
        Offset(24.0, botY + headH * 0.5),
        Offset(24.0, botY + 8.0),
        strokeAccent,
      );
    } else {
      // Rack tom L-rod mount bracket on left side
      canvas.drawLine(
        Offset(left - 3.5, topY + shellHeight * 0.45),
        Offset(left, topY + shellHeight * 0.45),
        strokeAccent,
      );
      canvas.drawLine(
        Offset(left - 3.5, topY + shellHeight * 0.45),
        Offset(left - 3.5, botY + 4.0),
        strokeAccent,
      );
    }
    // Single drumstick tip poised above batter head
    canvas.drawLine(
      Offset(33.5, topY - 6.5),
      Offset(25.0, topY - 0.5),
      strokeAccent,
    );
    canvas.drawCircle(Offset(25.0, topY - 0.5), 1.4, fillAccent);
  }

  void _paintRideCymbal(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow,
    Paint fillAccent,
  ) {
    canvas.drawLine(const Offset(24, 28), const Offset(24, 41), strokeAccent);
    canvas.save();
    canvas.translate(24, 24);
    canvas.rotate(-0.14 + 0.08 * impulse);
    canvas.drawOval(
      Rect.fromCenter(center: Offset.zero, width: 36, height: 14),
      fillGlow,
    );
    canvas.drawOval(
      Rect.fromCenter(center: Offset.zero, width: 36, height: 14),
      strokeMain,
    );
    canvas.drawOval(
      Rect.fromCenter(center: Offset.zero, width: 25, height: 9.2),
      strokeAccent,
    );
    canvas.drawOval(
      Rect.fromCenter(center: const Offset(0, -1.5), width: 11.0, height: 5.4),
      fillAccent,
    );
    canvas.drawLine(const Offset(4, -3), const Offset(16, -13), strokeAccent);
    canvas.drawCircle(const Offset(4, -3), 1.7, fillAccent);
    canvas.restore();
  }

  /// Studio Sub-Bass Enclosure Frame + Clean Fundamental Sub-Sine Waveform.
  void _paintSubBassWaveCore(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow,
    Paint fillAccent,
  ) {
    final frame = RRect.fromRectAndRadius(
      const Rect.fromLTWH(7.5, 10.5, 33.0, 27.0),
      const Radius.circular(6.5),
    );
    canvas.drawRRect(frame, fillGlow);
    canvas.drawRRect(frame, strokeMain);

    final wave = Path();
    final amp = 7.2 + 2.6 * impulse.abs();
    for (int i = 0; i <= 28; i++) {
      final t = i / 28.0;
      final x = 11.0 + t * 26.0;
      final y = 24.0 - math.sin((t * 1.5 + idlePhase) * math.pi * 2.0) * amp;
      i == 0 ? wave.moveTo(x, y) : wave.lineTo(x, y);
    }
    final wavePaint =
        Paint()
          ..color = strokeAccent.color
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2.3
          ..strokeCap = StrokeCap.round
          ..isAntiAlias = true;
    canvas.drawPath(wave, wavePaint);
    canvas.drawCircle(const Offset(11.0, 24.0), 1.6, fillAccent);
    canvas.drawCircle(const Offset(37.0, 24.0), 1.6, fillAccent);
  }

  /// Authentic 7-White + 5-Black Piano Octave Keybed with Highlighted Voicing Keys & Harmonic Arcs.
  void _paintChordKeys(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow,
    Paint fillMain,
    Paint fillAccent, {
    required List<int> activeWhiteKeys,
    required int arcCount,
  }) {
    const left = 6.5;
    const top = 19.5;
    const width = 35.0;
    const height = 19.5;
    const keyCount = 7;
    const keyW = width / keyCount;

    final keyBed = RRect.fromRectAndRadius(
      const Rect.fromLTWH(left, top, width, height),
      const Radius.circular(3.0),
    );
    canvas.drawRRect(keyBed, fillGlow);

    // Highlight active chord notes (e.g. C-E-G triad vs C-E-G-B seventh/ninth)
    for (final k in activeWhiteKeys) {
      if (k >= 0 && k < keyCount) {
        canvas.drawRRect(
          RRect.fromRectAndRadius(
            Rect.fromLTWH(
              left + k * keyW + 0.8,
              top + 0.8,
              keyW - 1.6,
              height - 1.6,
            ),
            const Radius.circular(1.4),
          ),
          fillGlow,
        );
        canvas.drawCircle(
          Offset(left + (k + 0.5) * keyW, top + height - 3.6),
          1.45,
          fillAccent,
        );
      }
    }

    // White key dividers
    for (int i = 1; i < keyCount; i++) {
      final x = left + i * keyW;
      canvas.drawLine(Offset(x, top), Offset(x, top + height), strokeMain);
    }
    canvas.drawRRect(keyBed, strokeMain);

    // 5 authentic recessed black sharp keys (C#, D#, F#, G#, A#)
    for (final gapIdx in const <int>[1, 2, 4, 5, 6]) {
      final bx = left + gapIdx * keyW - 1.65;
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTWH(bx, top, 3.3, height * 0.56),
          const Radius.circular(1.0),
        ),
        fillMain,
      );
    }

    // Harmonic resonance arcs above keyboard
    for (int a = 1; a <= arcCount; a++) {
      final r = 5.0 + a * 3.6 + impulse.abs() * 1.2;
      canvas.drawArc(
        Rect.fromCircle(center: const Offset(24.0, 17.5), radius: r),
        -math.pi + 0.52,
        math.pi - 1.04,
        false,
        strokeAccent,
      );
    }
  }

  void _paintVocalCondenserMic(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow,
    Paint fillAccent,
  ) {
    canvas.drawCircle(const Offset(24, 22), 15.0, fillGlow);
    final capsule = RRect.fromRectAndRadius(
      const Rect.fromLTWH(19.2, 9.0, 9.6, 15.5),
      const Radius.circular(4.8),
    );
    canvas.drawRRect(capsule, strokeMain);
    canvas.drawLine(
      const Offset(20.5, 13.8),
      const Offset(27.5, 13.8),
      strokeAccent,
    );
    canvas.drawLine(
      const Offset(20.5, 17.6),
      const Offset(27.5, 17.6),
      strokeAccent,
    );
    canvas.drawArc(
      const Rect.fromLTWH(15.2, 13.0, 17.6, 15.5),
      0.0,
      math.pi,
      false,
      strokeMain,
    );
    canvas.drawLine(const Offset(24, 28.5), const Offset(24, 38.0), strokeMain);
    canvas.drawLine(
      const Offset(18.5, 38.0),
      const Offset(29.5, 38.0),
      strokeMain,
    );
    final boost = 2.6 * impulse.abs();
    for (final (double x, double h) in <(double, double)>[
      (9.0, 6.5 + boost),
      (12.2, 12.0 + boost),
      (35.8, 12.0 + boost),
      (39.0, 6.5 + boost),
    ]) {
      canvas.drawLine(
        Offset(x, 19.0 - h * 0.5),
        Offset(x, 19.0 + h * 0.5),
        strokeAccent,
      );
    }
    canvas.drawCircle(const Offset(24, 11.2), 1.1, fillAccent);
  }

  void _paintAcid303Wave(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow,
    Paint fillAccent,
  ) {
    canvas.drawCircle(const Offset(24, 24), 15.5, fillGlow);
    final path =
        Path()
          ..moveTo(7, 32)
          ..lineTo(16, 12)
          ..lineTo(16, 30)
          ..lineTo(28, 10)
          ..lineTo(28, 30)
          ..lineTo(41, 14);
    canvas.drawPath(path, strokeMain);
    canvas.drawCircle(const Offset(16, 12), 2.1, fillAccent);
    canvas.drawCircle(const Offset(28, 10), 2.1, fillAccent);
    canvas.drawLine(
      const Offset(7, 35.5),
      const Offset(41, 35.5),
      strokeAccent,
    );
  }

  void _paintSweepArrow(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow, {
    required bool up,
  }) {
    canvas.drawCircle(const Offset(24, 24), 15.0, fillGlow);
    final yStart = up ? 34.5 : 13.5;
    final yEnd = up ? 12.0 : 36.0;
    final path =
        Path()
          ..moveTo(9, yStart)
          ..quadraticBezierTo(23, yStart, 37, yEnd);
    canvas.drawPath(path, strokeMain);
    canvas.drawLine(
      Offset(37, yEnd),
      Offset(29.5, yEnd + (up ? 1.8 : -1.8)),
      strokeAccent,
    );
    canvas.drawLine(
      Offset(37, yEnd),
      Offset(35.2, yEnd + (up ? 7.8 : -7.8)),
      strokeAccent,
    );
  }

  void _paintShakerGrains(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow,
    Paint fillAccent,
  ) {
    canvas.save();
    canvas.translate(24, 24);
    canvas.rotate(0.26 + 0.16 * impulse);
    final body = RRect.fromRectAndRadius(
      const Rect.fromLTWH(-7.5, -13.5, 15.0, 22.0),
      const Radius.circular(7.0),
    );
    canvas.drawRRect(body, fillGlow);
    canvas.drawRRect(body, strokeMain);
    canvas.drawLine(
      const Offset(-7.0, -2.5),
      const Offset(7.0, -2.5),
      strokeAccent,
    );
    canvas.drawLine(const Offset(0, 8.5), const Offset(0, 16.5), strokeMain);
    for (final pt in const <Offset>[
      Offset(-2.8, -7.5),
      Offset(2.8, -6.5),
      Offset(-2.2, 2.5),
      Offset(2.6, 3.8),
    ]) {
      canvas.drawCircle(pt, 1.35, fillAccent);
    }
    canvas.restore();
  }

  void _paintTambourine(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow,
    Paint fillAccent,
  ) {
    const c = Offset(24, 24);
    canvas.drawCircle(c, 14.5, fillGlow);
    canvas.drawArc(
      Rect.fromCircle(center: c, radius: 13.5),
      -math.pi * 1.15,
      math.pi * 1.65,
      false,
      strokeMain,
    );
    canvas.drawArc(
      Rect.fromCircle(center: c, radius: 10.2),
      -math.pi * 1.10,
      math.pi * 1.55,
      false,
      strokeAccent,
    );
    for (int i = 0; i < 5; i++) {
      final a = -math.pi * 1.05 + i * (math.pi * 1.45 / 4.0);
      canvas.drawCircle(
        Offset(c.dx + 13.5 * math.cos(a), c.dy + 13.5 * math.sin(a)),
        2.1,
        fillAccent,
      );
    }
  }

  void _paintCowbell(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow,
    Paint fillAccent,
  ) {
    final bell =
        Path()
          ..moveTo(16.5, 11.5)
          ..lineTo(31.5, 11.5)
          ..lineTo(36.5, 34.5)
          ..lineTo(11.5, 34.5)
          ..close();
    canvas.drawPath(bell, fillGlow);
    canvas.drawPath(bell, strokeMain);
    // Mouth lip ellipse + top mounting clamp
    canvas.drawOval(const Rect.fromLTWH(11.5, 32.0, 25.0, 4.8), strokeAccent);
    canvas.drawRRect(
      RRect.fromRectAndRadius(
        const Rect.fromLTWH(20.5, 7.2, 7.0, 4.3),
        const Radius.circular(1.4),
      ),
      strokeAccent,
    );
    canvas.drawLine(
      const Offset(30.0, 17.0),
      const Offset(39.0, 10.0),
      strokeAccent,
    );
    canvas.drawCircle(const Offset(29.5, 17.5), 1.7, fillAccent);
  }

  void _paintClaveBars(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow,
    Paint fillAccent,
  ) {
    canvas.drawCircle(const Offset(24, 24), 14.0, fillGlow);
    final barMain =
        Paint()
          ..color = strokeMain.color
          ..style = PaintingStyle.stroke
          ..strokeWidth = 3.4
          ..strokeCap = StrokeCap.round
          ..isAntiAlias = true;
    final barAccent =
        Paint()
          ..color = strokeAccent.color
          ..style = PaintingStyle.stroke
          ..strokeWidth = 3.0
          ..strokeCap = StrokeCap.round
          ..isAntiAlias = true;
    canvas.drawLine(const Offset(10, 32), const Offset(36, 14), barMain);
    canvas.drawLine(const Offset(12, 14), const Offset(36, 32), barAccent);
    canvas.drawCircle(const Offset(24, 23), 2.3, fillAccent);
  }

  void _paintLaserZap(
    Canvas canvas,
    Paint strokeMain,
    Paint strokeAccent,
    Paint fillGlow,
    Paint fillAccent,
  ) {
    canvas.drawCircle(const Offset(24, 24), 15.0, fillGlow);
    final bolt =
        Path()
          ..moveTo(26.5, 7.5)
          ..lineTo(13.5, 24.5)
          ..lineTo(23.0, 24.5)
          ..lineTo(19.5, 40.5)
          ..lineTo(34.5, 21.5)
          ..lineTo(25.0, 21.5)
          ..close();
    canvas.drawPath(bolt, fillGlow);
    canvas.drawPath(bolt, strokeMain);
    canvas.drawCircle(const Offset(24.0, 23.0), 1.8, fillAccent);
  }

  @override
  bool shouldRepaint(covariant PadVectorArtworkPainter oldDelegate) =>
      oldDelegate.kind != kind ||
      oldDelegate.color != color ||
      oldDelegate.isLightMode != isLightMode ||
      oldDelegate.isTriggered != isTriggered ||
      (oldDelegate.impulse - impulse).abs() > 1e-3 ||
      (oldDelegate.idlePhase - idlePhase).abs() > 1e-3;
}
