import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// Shared scrollbar sizing and opacity tokens for Tondaw workspaces.
const double kTonaScrollbarIdleThickness = 4.0;
const double kTonaScrollbarActiveThickness = 6.0;
const double kTonaScrollbarRadius = 3.0;
const double kTonaScrollbarCrossAxisMargin = 1.5;
const double kTonaScrollbarMainAxisMargin = 2.0;
const double kTonaScrollbarIdleAlpha = 0.22;
const double kTonaScrollbarHoveredAlpha = 0.38;
const double kTonaScrollbarDraggedAlpha = 0.52;

const double _kMinScrollableExtentPx = 0.5;
const double _kMinEffectiveScrollDeltaPx = 0.1;

/// Returns true when [event] should yield to horizontal scrolling rather than
/// mutating a rotary knob, fader, or inline visualizer parameter under the cursor.
bool shouldYieldPointerScrollToHorizontalShelf(
  BuildContext context,
  PointerScrollEvent event,
) {
  final dx = event.scrollDelta.dx;
  final dy = event.scrollDelta.dy;
  if (dy.abs() < _kMinEffectiveScrollDeltaPx) {
    return true;
  }
  if (dx != 0.0 && dx.abs() >= dy.abs()) {
    return true;
  }
  if (HardwareKeyboard.instance.isShiftPressed) {
    final hScroll = Scrollable.maybeOf(context, axis: Axis.horizontal);
    if (hScroll != null &&
        hScroll.position.hasContentDimensions &&
        hScroll.position.maxScrollExtent > _kMinScrollableExtentPx) {
      return true;
    }
  }
  return false;
}

/// Builds the subtle, theme-matched [ScrollbarThemeData] used across scrollable
/// studio panes (code editor, timeline lanes, browser lists, and dialogs).
ScrollbarThemeData buildTonaScrollbarTheme(Color thumbBaseColor) =>
    ScrollbarThemeData(
      thickness: WidgetStateProperty.resolveWith<double>(
        (Set<WidgetState> states) =>
            states.contains(WidgetState.hovered) ||
                    states.contains(WidgetState.dragged)
                ? kTonaScrollbarActiveThickness
                : kTonaScrollbarIdleThickness,
      ),
      radius: const Radius.circular(kTonaScrollbarRadius),
      crossAxisMargin: kTonaScrollbarCrossAxisMargin,
      mainAxisMargin: kTonaScrollbarMainAxisMargin,
      thumbColor: WidgetStateProperty.resolveWith<Color>(
        (Set<WidgetState> states) => thumbBaseColor.withValues(
          alpha:
              states.contains(WidgetState.dragged)
                  ? kTonaScrollbarDraggedAlpha
                  : states.contains(WidgetState.hovered)
                  ? kTonaScrollbarHoveredAlpha
                  : kTonaScrollbarIdleAlpha,
        ),
      ),
      trackColor: const WidgetStatePropertyAll<Color>(Colors.transparent),
      trackBorderColor: const WidgetStatePropertyAll<Color>(Colors.transparent),
    );

bool _disallowsUserScrolling(ScrollPhysics? physics) {
  ScrollPhysics? current = physics;
  while (current != null) {
    if (current is NeverScrollableScrollPhysics ||
        !current.allowUserScrolling) {
      return true;
    }
    current = current.parent;
  }
  return false;
}

/// Studio-wide [ScrollBehavior] that prevents Flutter's default desktop/web
/// [Scrollbar] from attaching to non-scrollable (`NeverScrollableScrollPhysics`)
/// views and uncontrolled narrow horizontal toolbar/chip strips.
final class TonaStudioScrollBehavior extends MaterialScrollBehavior {
  const TonaStudioScrollBehavior();

  @override
  Set<PointerDeviceKind> get dragDevices => <PointerDeviceKind>{
    ...super.dragDevices,
    PointerDeviceKind.trackpad,
  };

  @override
  Widget buildScrollbar(
    BuildContext context,
    Widget child,
    ScrollableDetails details,
  ) {
    final Scrollable? scrollable =
        context.widget is Scrollable ? context.widget as Scrollable : null;
    if (_disallowsUserScrolling(details.physics) ||
        _disallowsUserScrolling(scrollable?.physics)) {
      return child;
    }
    if (axisDirectionToAxis(details.direction) == Axis.horizontal &&
        details.controller == null) {
      return child;
    }
    return super.buildScrollbar(context, child, details);
  }
}

/// Suppresses auto-attached desktop/web scrollbars on synchronized gutters,
/// rulers, headers, non-scrollable grids, and narrow tab/chip strips — even
/// when mounted outside [TonaLiveStudioApp]'s root [MaterialApp].
class TonaNoScrollbar extends StatelessWidget {
  const TonaNoScrollbar({required this.child, super.key});

  final Widget child;

  @override
  Widget build(BuildContext context) => ScrollConfiguration(
    behavior: ScrollConfiguration.of(context).copyWith(scrollbars: false),
    child: child,
  );
}

/// Horizontal-only scrollable shelf (Device Rack, Mix Console strips) that:
/// - Owns an explicit [ScrollController] so Tondaw's subtle horizontal scrollbar
///   renders whenever content overflows horizontally.
/// - Smoothly scrolls left/right on trackpad horizontal swipes (`dx != 0`),
///   `Shift + wheel`, and unmodified vertical mouse-wheel over non-knob areas.
class TonaHorizontalWheelShelf extends StatefulWidget {
  const TonaHorizontalWheelShelf({
    required this.child,
    this.controller,
    this.scrollViewKey,
    this.clipBehavior = Clip.hardEdge,
    this.padding = EdgeInsets.zero,
    this.translateUnmodifiedVerticalWheel = true,
    super.key,
  });

  final Widget child;
  final ScrollController? controller;
  final Key? scrollViewKey;
  final Clip clipBehavior;
  final EdgeInsetsGeometry padding;
  final bool translateUnmodifiedVerticalWheel;

  @override
  State<TonaHorizontalWheelShelf> createState() =>
      _TonaHorizontalWheelShelfState();
}

class _HorizontalShelfScrollPhysics extends ScrollPhysics {
  const _HorizontalShelfScrollPhysics({
    required this.shouldYieldToVerticalAncestor,
    super.parent,
  });

  final bool Function() shouldYieldToVerticalAncestor;

  @override
  _HorizontalShelfScrollPhysics applyTo(ScrollPhysics? ancestor) =>
      _HorizontalShelfScrollPhysics(
        shouldYieldToVerticalAncestor: shouldYieldToVerticalAncestor,
        parent: buildParent(ancestor),
      );

  @override
  bool shouldAcceptUserOffset(ScrollMetrics position) {
    if (shouldYieldToVerticalAncestor()) {
      return false;
    }
    return super.shouldAcceptUserOffset(position);
  }
}

class _TonaHorizontalWheelShelfState extends State<TonaHorizontalWheelShelf> {
  ScrollController? _ownedController;
  PointerScrollEvent? _activePointerScrollEvent;

  ScrollController get _effectiveController =>
      widget.controller ?? (_ownedController ??= ScrollController());

  @override
  void didUpdateWidget(covariant TonaHorizontalWheelShelf oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.controller != null && _ownedController != null) {
      _ownedController!.dispose();
      _ownedController = null;
    }
  }

  @override
  void dispose() {
    _ownedController?.dispose();
    super.dispose();
  }

  bool _ancestorVerticalScrollableCanScroll(double dy) {
    final vScroll = Scrollable.maybeOf(context, axis: Axis.vertical);
    if (vScroll == null || !vScroll.position.hasContentDimensions) {
      return false;
    }
    final vPos = vScroll.position;
    if (vPos.maxScrollExtent <= _kMinScrollableExtentPx) {
      return false;
    }
    if (dy > 0.0) {
      return vPos.pixels < vPos.maxScrollExtent - _kMinEffectiveScrollDeltaPx;
    }
    if (dy < 0.0) {
      return vPos.pixels > vPos.minScrollExtent + _kMinEffectiveScrollDeltaPx;
    }
    return false;
  }

  bool _shouldYieldActiveScrollToVerticalAncestor() {
    final ev = _activePointerScrollEvent;
    if (ev == null) return false;
    final hw = HardwareKeyboard.instance;
    if (hw.isShiftPressed ||
        hw.isControlPressed ||
        hw.isMetaPressed ||
        hw.isAltPressed) {
      return false;
    }
    final dx = ev.scrollDelta.dx;
    final dy = ev.scrollDelta.dy;
    if (dy.abs() <= dx.abs() || dy.abs() < _kMinEffectiveScrollDeltaPx) {
      return false;
    }
    return _ancestorVerticalScrollableCanScroll(dy);
  }

  void _captureInnerPointerSignal(PointerSignalEvent event) {
    if (event is PointerScrollEvent) {
      _activePointerScrollEvent = event;
    }
  }

  void _handlePointerSignal(PointerSignalEvent event) {
    final yieldedToVertical =
        event is PointerScrollEvent &&
        _shouldYieldActiveScrollToVerticalAncestor();
    _activePointerScrollEvent = null;
    if (event is! PointerScrollEvent) return;
    final hw = HardwareKeyboard.instance;
    if (hw.isControlPressed || hw.isMetaPressed || hw.isAltPressed) return;
    final ctrl = _effectiveController;
    if (!ctrl.hasClients || !ctrl.position.hasContentDimensions) return;
    final pos = ctrl.position;
    if (pos.maxScrollExtent <= _kMinScrollableExtentPx) return;

    final dx = event.scrollDelta.dx;
    final dy = event.scrollDelta.dy;
    if (yieldedToVertical) {
      // Apply any minor horizontal component directly without claiming
      // PointerSignalResolver so the ancestor vertical Scrollable scrolls smoothly.
      if (dx.abs() >= _kMinEffectiveScrollDeltaPx) {
        final target = (pos.pixels + dx).clamp(
          pos.minScrollExtent,
          pos.maxScrollExtent,
        );
        if ((target - pos.pixels).abs() > _kMinEffectiveScrollDeltaPx) {
          ctrl.jumpTo(target);
        }
      }
      return;
    }
    final bool hasExplicitHorizontal = dx.abs() >= _kMinEffectiveScrollDeltaPx;
    final bool useVerticalFallback =
        !hasExplicitHorizontal &&
        dy.abs() >= _kMinEffectiveScrollDeltaPx &&
        (hw.isShiftPressed || widget.translateUnmodifiedVerticalWheel);
    if (!hasExplicitHorizontal && !useVerticalFallback) return;

    // When dx != 0 with minor dy, SingleChildScrollView(Axis.horizontal) already
    // handles dx unless a vertical child claimed it; only fallback-register when
    // dx == 0 (unmodified vertical mouse wheel over horizontal shelf).
    if (useVerticalFallback && !hw.isShiftPressed) {
      GestureBinding.instance.pointerSignalResolver.register(event, (
        PointerEvent resolved,
      ) {
        if (!mounted || !ctrl.hasClients) return;
        final curPos = ctrl.position;
        final target = (curPos.pixels + dy).clamp(
          curPos.minScrollExtent,
          curPos.maxScrollExtent,
        );
        if ((target - curPos.pixels).abs() > _kMinEffectiveScrollDeltaPx) {
          ctrl.jumpTo(target);
        }
        if (resolved is PointerScrollEvent) {
          resolved.respond(allowPlatformDefault: false);
        }
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final basePhysics = ScrollConfiguration.of(
      context,
    ).getScrollPhysics(context);
    return Listener(
      behavior: HitTestBehavior.translucent,
      onPointerSignal: _handlePointerSignal,
      child: SingleChildScrollView(
        key: widget.scrollViewKey,
        controller: _effectiveController,
        scrollDirection: Axis.horizontal,
        physics: _HorizontalShelfScrollPhysics(
          shouldYieldToVerticalAncestor:
              _shouldYieldActiveScrollToVerticalAncestor,
          parent: basePhysics,
        ),
        clipBehavior: widget.clipBehavior,
        child: Listener(
          behavior: HitTestBehavior.translucent,
          onPointerSignal: _captureInnerPointerSignal,
          child: Padding(padding: widget.padding, child: widget.child),
        ),
      ),
    );
  }
}
