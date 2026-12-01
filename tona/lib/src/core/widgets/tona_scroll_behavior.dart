import 'package:flutter/material.dart';

/// Shared scrollbar sizing and opacity tokens for Tona DAW workspaces.
const double kTonaScrollbarIdleThickness = 4.0;
const double kTonaScrollbarActiveThickness = 6.0;
const double kTonaScrollbarRadius = 3.0;
const double kTonaScrollbarCrossAxisMargin = 1.5;
const double kTonaScrollbarMainAxisMargin = 2.0;
const double kTonaScrollbarIdleAlpha = 0.22;
const double kTonaScrollbarHoveredAlpha = 0.38;
const double kTonaScrollbarDraggedAlpha = 0.52;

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
