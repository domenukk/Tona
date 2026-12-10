import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../preferences/theme_manager.dart';
import '../studio/device_card_visualizer_painters.dart'
    show EqEightFrequencyResponsePainter;
import 'code_pad_geometry.dart';

part 'code_pad_mini_painters_part.dart';

/// Transient visual feedback ring emitted when a user taps/auditions a note or drum step.
@immutable
final class CodePadAuditionPulse {
  const CodePadAuditionPulse({
    required this.contentRect,
    required this.accentColor,
    required this.startedAtMs,
  });

  final Rect contentRect;
  final Color accentColor;
  final int startedAtMs;
}

/// Active live-scrub override painted under a numeric literal during a drag gesture.
@immutable
final class CodePadLiveScrubOverride {
  const CodePadLiveScrubOverride({
    required this.tokenKey,
    required this.normalizedValue,
  });

  final String tokenKey;
  final double normalizedValue;
}

/// Reads a scroll controller's pixel offset safely even during a 1-frame Word Wrap swap
/// when Flutter briefly keeps both old and new [ScrollPosition] clients attached.
double safeCodePadScrollOffset(ScrollController? ctrl) {
  if (ctrl == null || !ctrl.hasClients) return 0.0;
  final positions = ctrl.positions;
  if (positions.isEmpty) return 0.0;
  final target = positions.length == 1 ? positions.first : positions.last;
  return target.hasPixels ? target.pixels : 0.0;
}

double _scrollOffsetOrZero(ScrollController? ctrl) =>
    safeCodePadScrollOffset(ctrl);

/// Paints calm token backdrops & normalized fill bars **behind** the transparent `TextField`.
///
/// In [CodePadInteractionMode.edit], renders ultra-subtle `2px` bottom fill hairlines beneath
/// scrubbable numeric literals. In [CodePadInteractionMode.perform], reveals soft borderless
/// tonal pills across numbers, `#tags`, notes, drum steps, and clickable `#section` headers.
final class CodePadBackdropOverlayPainter extends CustomPainter {
  CodePadBackdropOverlayPainter({
    required this.geometry,
    required this.interactionMode,
    required this.hoveredTokenKeyListenable,
    required this.activeScrubOverrideListenable,
    required this.remoteSlidies,
    required this.studioTheme,
    required this.isLightMode,
    required this.verticalScroll,
    required this.horizontalScroll,
    required this.wordWrap,
    super.repaint,
  });

  final CodePadGeometrySnapshot geometry;
  final CodePadInteractionMode interactionMode;
  final ValueListenable<String?> hoveredTokenKeyListenable;
  final ValueListenable<CodePadLiveScrubOverride?>
  activeScrubOverrideListenable;
  final Map<String, RemoteSliderSlidieState> remoteSlidies;
  final StudioThemeData studioTheme;
  final bool isLightMode;
  final ScrollController verticalScroll;
  final ScrollController horizontalScroll;
  final bool wordWrap;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 1.0 || size.height <= 1.0 || geometry.tokens.isEmpty) {
      return;
    }
    final scrollY = _scrollOffsetOrZero(verticalScroll);
    final scrollX = wordWrap ? 0.0 : _scrollOffsetOrZero(horizontalScroll);
    final isPerform = interactionMode == CodePadInteractionMode.perform;
    final hoveredTokenKey = hoveredTokenKeyListenable.value;
    final activeScrubOverride = activeScrubOverrideListenable.value;

    canvas
      ..save()
      ..clipRect(Offset.zero & size);

    for (final tok in geometry.tokens) {
      final r = tok.contentRect.shift(Offset(-scrollX, -scrollY));
      if (r.bottom < -4.0 || r.top > size.height + 4.0) continue;
      if (r.right < -4.0 || r.left > size.width + 4.0) continue;

      final isHovered = tok.tokenKey == hoveredTokenKey;
      switch (tok) {
        case CodePadNumericToken(
          :final lens,
          :final accentColor,
          :final tokenKey,
        ):
          final remote = remoteSlidies[lens.paramName];
          final effectiveColor =
              remote != null
                  ? adaptCodePadAccent(
                    remote.peerColor,
                    isLightMode: isLightMode,
                  )
                  : accentColor;
          final bool isActiveScrub =
              activeScrubOverride != null &&
              activeScrubOverride.tokenKey == tokenKey;
          final double norm =
              isActiveScrub
                  ? activeScrubOverride.normalizedValue
                  : normalizeInCodeValue(
                    lens,
                    remote?.value ?? lens.numericValue ?? lens.defaultVal,
                  );
          final pill = Rect.fromLTRB(
            r.left - 1.5,
            r.top + 1.0,
            r.right + 1.5,
            r.bottom - 1.0,
          );
          final clampedNorm = norm.clamp(0.0, 1.0);
          final isBipolar = lens.minVal < 0.0 && lens.maxVal > 0.0;
          final zeroNorm =
              isBipolar ? normalizeInCodeValue(lens, 0.0).clamp(0.0, 1.0) : 0.0;
          final fillStartFrac =
              isBipolar ? math.min(zeroNorm, clampedNorm) : 0.0;
          final fillEndFrac =
              isBipolar ? math.max(zeroNorm, clampedNorm) : clampedNorm;

          if (isPerform || isHovered || isActiveScrub || remote != null) {
            canvas.drawRRect(
              RRect.fromRectAndRadius(pill, const Radius.circular(3.5)),
              Paint()
                ..color = effectiveColor.withValues(
                  alpha: isActiveScrub ? 0.16 : (isPerform ? 0.11 : 0.08),
                ),
            );
            final fillLeft = pill.left + pill.width * fillStartFrac;
            final fillW = math.max(
              2.0,
              pill.width * (fillEndFrac - fillStartFrac),
            );
            canvas.drawRRect(
              RRect.fromRectAndRadius(
                Rect.fromLTWH(
                  math.min(fillLeft, pill.right - fillW),
                  pill.top,
                  fillW,
                  pill.height,
                ),
                const Radius.circular(3.5),
              ),
              Paint()
                ..color = effectiveColor.withValues(
                  alpha: isActiveScrub ? 0.30 : (isPerform ? 0.22 : 0.15),
                ),
            );
          }
          final barTop = r.bottom - CodePadConstants.editModeFillBarHeightPx;
          final barTrack = Rect.fromLTWH(
            r.left,
            barTop,
            r.width,
            CodePadConstants.editModeFillBarHeightPx,
          );
          canvas.drawRRect(
            RRect.fromRectAndRadius(barTrack, const Radius.circular(1.0)),
            Paint()
              ..color = effectiveColor.withValues(
                alpha: isLightMode ? 0.16 : 0.14,
              ),
          );
          final barFillLeft = r.left + r.width * fillStartFrac;
          final barFillW = math.max(
            2.0,
            r.width * (fillEndFrac - fillStartFrac),
          );
          canvas.drawRRect(
            RRect.fromRectAndRadius(
              Rect.fromLTWH(
                math.min(barFillLeft, r.right - barFillW),
                barTop,
                barFillW,
                CodePadConstants.editModeFillBarHeightPx,
              ),
              const Radius.circular(1.0),
            ),
            Paint()
              ..color = effectiveColor.withValues(
                alpha:
                    isActiveScrub || isPerform || isHovered
                        ? 0.85
                        : (isLightMode ? 0.36 : 0.32),
              ),
          );
          if (isBipolar) {
            final zeroX = r.left + r.width * zeroNorm;
            canvas.drawRect(
              Rect.fromLTWH(
                zeroX - 0.5,
                barTop - 0.5,
                1.0,
                CodePadConstants.editModeFillBarHeightPx + 1.0,
              ),
              Paint()
                ..color = studioTheme.secondaryText.withValues(alpha: 0.55),
            );
          }

        case CodePadTagToken(:final accentColor):
          if (isPerform || isHovered) {
            final pill = r.inflate(1.5).deflate(0.5);
            canvas.drawRRect(
              RRect.fromRectAndRadius(pill, const Radius.circular(3.5)),
              Paint()
                ..color = accentColor.withValues(
                  alpha: isHovered ? 0.22 : 0.12,
                ),
            );
          }

        case CodePadNoteToken(
          :final accentColor,
          :final isRest,
          :final velocity,
        ):
          if (isPerform || isHovered) {
            final pill = Rect.fromLTRB(
              r.left - 1.5,
              r.top + 1.5,
              r.right + 1.5,
              r.bottom - 1.5,
            );
            final alpha =
                isRest
                    ? (isHovered ? 0.12 : 0.05)
                    : (isHovered
                        ? 0.26
                        : (0.09 + velocity.clamp(0.0, 1.0) * 0.12));
            canvas.drawRRect(
              RRect.fromRectAndRadius(pill, const Radius.circular(3.0)),
              Paint()
                ..color = (isRest ? studioTheme.mutedText : accentColor)
                    .withValues(alpha: alpha),
            );
          }

        case CodePadDrumStepToken(:final accentColor, :final cell):
          if (isPerform || isHovered) {
            final pill = Rect.fromLTRB(
              r.left - 1.5,
              r.top + 1.5,
              r.right + 1.5,
              r.bottom - 1.5,
            );
            final isOn = cell.state != DrumStepState.off;
            final alpha =
                isOn
                    ? (isHovered
                        ? 0.30
                        : (0.10 + cell.velocity.clamp(0.0, 1.0) * 0.14))
                    : (isHovered ? 0.14 : 0.05);
            canvas.drawRRect(
              RRect.fromRectAndRadius(pill, const Radius.circular(3.0)),
              Paint()
                ..color = (isOn ? accentColor : studioTheme.mutedText)
                    .withValues(alpha: alpha),
            );
          }

        case CodePadSectionHeaderToken(:final accentColor):
          if (isPerform || isHovered) {
            final pill = Rect.fromLTRB(
              r.left - 2.0,
              r.top + 1.0,
              r.right + 2.0,
              r.bottom - 1.0,
            );
            canvas.drawRRect(
              RRect.fromRectAndRadius(pill, const Radius.circular(3.5)),
              Paint()
                ..color = accentColor.withValues(
                  alpha: isHovered ? 0.22 : 0.10,
                ),
            );
          }
      }
    }

    canvas.restore();
  }

  @override
  bool shouldRepaint(covariant CodePadBackdropOverlayPainter oldDelegate) =>
      !identical(oldDelegate.geometry, geometry) ||
      oldDelegate.interactionMode != interactionMode ||
      oldDelegate.hoveredTokenKeyListenable != hoveredTokenKeyListenable ||
      oldDelegate.activeScrubOverrideListenable !=
          activeScrubOverrideListenable ||
      !identical(oldDelegate.remoteSlidies, remoteSlidies) ||
      oldDelegate.studioTheme != studioTheme ||
      oldDelegate.isLightMode != isLightMode ||
      oldDelegate.wordWrap != wordWrap;
}

/// 60 FPS zero-relayout overlay painter for sweeping pattern playheads, active sounding
/// token glows (`active_source_spans` or live beat step), and tap-audition feedback pulses.
///
/// Driven strictly by `repaint` listenables so `TonaSyntaxTextController.buildTextSpan` is
/// never invalidated during playback (`spanComputationCount` stays flat).
final class CodePadPlayheadOverlayPainter extends CustomPainter {
  CodePadPlayheadOverlayPainter({
    required this.geometry,
    required this.controller,
    required this.enabled,
    required this.isLightMode,
    required this.verticalScroll,
    required this.horizontalScroll,
    required this.wordWrap,
    required this.auditionPulseNotifier,
    super.repaint,
  });

  final CodePadGeometrySnapshot geometry;
  final TonaStudioController controller;
  final bool enabled;
  final bool isLightMode;
  final ScrollController verticalScroll;
  final ScrollController horizontalScroll;
  final bool wordWrap;
  final ValueListenable<CodePadAuditionPulse?> auditionPulseNotifier;

  @override
  void paint(Canvas canvas, Size size) {
    if (size.width <= 1.0 || size.height <= 1.0) return;
    final scrollY = _scrollOffsetOrZero(verticalScroll);
    final scrollX = wordWrap ? 0.0 : _scrollOffsetOrZero(horizontalScroll);

    canvas
      ..save()
      ..clipRect(Offset.zero & size);

    // Audition pulse feedback renders even while transport is paused or playhead toggled off.
    final pulse = auditionPulseNotifier.value;
    if (pulse != null) {
      final elapsed = DateTime.now().millisecondsSinceEpoch - pulse.startedAtMs;
      if (elapsed >= 0 && elapsed <= CodePadConstants.auditionPulseDurationMs) {
        final t =
            1.0 -
            (elapsed / CodePadConstants.auditionPulseDurationMs).clamp(
              0.0,
              1.0,
            );
        final rect = pulse.contentRect
            .shift(Offset(-scrollX, -scrollY))
            .inflate(2.0 + (1.0 - t) * 3.0);
        canvas.drawRRect(
          RRect.fromRectAndRadius(rect, const Radius.circular(4.0)),
          Paint()
            ..color = pulse.accentColor.withValues(alpha: 0.22 * t)
            ..style = PaintingStyle.fill,
        );
        canvas.drawRRect(
          RRect.fromRectAndRadius(rect, const Radius.circular(4.0)),
          Paint()
            ..color = pulse.accentColor.withValues(alpha: 0.85 * t)
            ..strokeWidth = 1.2
            ..style = PaintingStyle.stroke,
        );
      }
    }

    if (!enabled || geometry.source.isEmpty) {
      canvas.restore();
      return;
    }

    final tele = controller.telemetryNotifier.value;
    final ctx = resolveCodePadActiveBeatContext(
      sections: geometry.sections,
      telemetry: tele,
      controllerIsPlaying: controller.isPlaying,
      controllerBeat: controller.transport.playheadBeat,
    );

    final activeSec = ctx.activeSection;
    final playAccent = adaptCodePadAccent(
      ctx.isPlaying ? AppConstants.statusGreen : AppConstants.accentCyan,
      isLightMode: isLightMode,
    );

    // 1. Subtle active section wash
    if (activeSec != null && ctx.isPlaying) {
      final secTop = activeSec.topY - scrollY;
      final secBottom = activeSec.bottomY - scrollY;
      if (secBottom > 0.0 && secTop < size.height) {
        canvas.drawRect(
          Rect.fromLTRB(
            0.0,
            math.max(0.0, secTop),
            size.width,
            math.min(size.height, secBottom),
          ),
          Paint()
            ..color = playAccent.withValues(alpha: isLightMode ? 0.04 : 0.035),
        );
      }
    }

    // 2. Per-pattern sweeping playheads across `[ ... ]` exact glyph coordinates
    final bool showPausedCursor = !ctx.isPlaying && ctx.songBeat > 1e-4;
    if (ctx.isPlaying || showPausedCursor) {
      final activeSecLower = activeSec?.cleanName.toLowerCase();
      final highlightedStepRects = <Rect>[];
      for (final pat in geometry.patterns) {
        final patSecLower = pat.sectionName.toLowerCase();
        final inActiveSec =
            activeSecLower == null ||
            patSecLower.isEmpty ||
            patSecLower == 'global' ||
            patSecLower == activeSecLower;
        if (!inActiveSec) continue;

        final dur = math.max(0.25, pat.totalBeats);
        final localPos = ((ctx.sectionLocalBeat % dur) + dur) % dur;

        double? needleX;
        double? needleTop;
        double? needleBottom;
        if (pat.stepRects.isNotEmpty) {
          CodePadStepGlyphRect chosen = pat.stepRects.last;
          for (final sr in pat.stepRects) {
            if (localPos < sr.startBeatInPattern + sr.durationBeats - 1e-6) {
              chosen = sr;
              break;
            }
          }
          final frac = ((localPos - chosen.startBeatInPattern) /
                  math.max(0.0625, chosen.durationBeats))
              .clamp(0.0, 1.0);
          final shifted = chosen.rect.shift(Offset(-scrollX, -scrollY));
          if (shifted.bottom >= 0.0 && shifted.top <= size.height) {
            needleX = shifted.left + shifted.width * frac;
            needleTop = shifted.top + 1.0;
            needleBottom = shifted.bottom - 1.0;
            if (ctx.isPlaying && tele.activeSourceSpans.isEmpty) {
              highlightedStepRects.add(shifted);
              canvas.drawRRect(
                RRect.fromRectAndRadius(
                  shifted.inflate(1.5),
                  const Radius.circular(3.0),
                ),
                Paint()
                  ..color = pat.accentColor.withValues(
                    alpha: isLightMode ? 0.24 : 0.22,
                  ),
              );
            }
          }
        } else if (pat.bracketRects.isNotEmpty) {
          final br = pat.bracketRects.first.shift(Offset(-scrollX, -scrollY));
          if (br.bottom >= 0.0 && br.top <= size.height) {
            needleX = br.left + br.width * (localPos / dur).clamp(0.0, 1.0);
            needleTop = br.top + 1.0;
            needleBottom = br.bottom - 1.0;
          }
        }

        if (needleX != null &&
            needleTop != null &&
            needleBottom != null &&
            needleX >= -2.0 &&
            needleX <= size.width + 2.0) {
          final needleColor = ctx.isPlaying ? pat.accentColor : playAccent;
          canvas.drawLine(
            Offset(needleX, needleTop),
            Offset(needleX, needleBottom),
            Paint()
              ..color = needleColor.withValues(
                alpha: ctx.isPlaying ? 0.92 : 0.65,
              )
              ..strokeWidth = 1.6
              ..strokeCap = StrokeCap.round,
          );
          if (ctx.isPlaying) {
            canvas.drawCircle(
              Offset(needleX, needleTop),
              2.0,
              Paint()..color = needleColor,
            );
          }
        }
      }

      // 3. Authoritative Rust `active_source_spans` token glow when streamed by engine
      if (ctx.isPlaying && tele.activeSourceSpans.isNotEmpty) {
        for (final (int sByte, int eByte, double _) in tele.activeSourceSpans) {
          final resolved = geometry.resolveActiveSourceSpan(
            sByte,
            eByte,
            playAccent,
          );
          if (resolved == null) continue;
          final shifted = resolved.rect.shift(Offset(-scrollX, -scrollY));
          if (shifted.bottom < 0.0 || shifted.top > size.height) continue;
          if (highlightedStepRects.contains(shifted)) continue;
          canvas.drawRRect(
            RRect.fromRectAndRadius(
              shifted.inflate(1.5),
              const Radius.circular(3.0),
            ),
            Paint()
              ..color = resolved.accentColor.withValues(
                alpha: isLightMode ? 0.26 : 0.24,
              ),
          );
        }
      }
    }

    canvas.restore();
  }

  @override
  bool shouldRepaint(covariant CodePadPlayheadOverlayPainter oldDelegate) =>
      !identical(oldDelegate.geometry, geometry) ||
      oldDelegate.controller != controller ||
      oldDelegate.enabled != enabled ||
      oldDelegate.isLightMode != isLightMode ||
      oldDelegate.wordWrap != wordWrap;
}

/// Live vertical beat-progress indicator painted along the active `#section` inside the line gutter.
final class CodePadGutterProgressPainter extends CustomPainter {
  CodePadGutterProgressPainter({
    required this.geometry,
    required this.controller,
    required this.enabled,
    required this.isLightMode,
    required this.verticalScroll,
    required this.topPadding,
    super.repaint,
  });

  final CodePadGeometrySnapshot geometry;
  final TonaStudioController controller;
  final bool enabled;
  final bool isLightMode;
  final ScrollController verticalScroll;
  final double topPadding;

  @override
  void paint(Canvas canvas, Size size) {
    if (!enabled || geometry.sections.isEmpty) return;
    final tele = controller.telemetryNotifier.value;
    final ctx = resolveCodePadActiveBeatContext(
      sections: geometry.sections,
      telemetry: tele,
      controllerIsPlaying: controller.isPlaying,
      controllerBeat: controller.transport.playheadBeat,
    );
    final sec = ctx.activeSection;
    if (sec == null) return;
    if (!ctx.isPlaying && ctx.songBeat <= 1e-4) return;

    final scrollY = _scrollOffsetOrZero(verticalScroll);
    final top = topPadding + sec.topY - scrollY;
    final bottom = topPadding + sec.bottomY - scrollY;
    final spanH = math.max(2.0, bottom - top);
    if (bottom < 0.0 || top > size.height) return;

    final fillH = spanH * ctx.sectionProgress;
    final accent = adaptCodePadAccent(
      ctx.isPlaying ? AppConstants.statusGreen : AppConstants.accentCyan,
      isLightMode: isLightMode,
    );

    canvas
      ..save()
      ..clipRect(Offset.zero & size)
      ..drawRect(
        Rect.fromLTWH(0.0, top, 3.0, fillH),
        Paint()..color = accent.withValues(alpha: 0.95),
      )
      ..drawCircle(Offset(1.8, top + fillH), 2.2, Paint()..color = accent)
      ..restore();
  }

  @override
  bool shouldRepaint(covariant CodePadGutterProgressPainter oldDelegate) =>
      !identical(oldDelegate.geometry, geometry) ||
      oldDelegate.controller != controller ||
      oldDelegate.enabled != enabled ||
      oldDelegate.isLightMode != isLightMode ||
      oldDelegate.topPadding != topPadding;
}
