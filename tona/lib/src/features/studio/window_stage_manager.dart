import 'package:flutter/material.dart';

import '../../core/bridge/tona_studio_controller.dart';
import '../preferences/theme_manager.dart';
import 'docking_layout_engine.dart';

/// Multi-Monitor Window Stage & Interactive Zone Splitter Bar (`Tracks AI.1 & AJ.1`).
///
/// Acts as a clean pass-through container for the primary studio workspace.
class WindowStageManager extends StatelessWidget {
  const WindowStageManager({
    required this.dockingEngine,
    required this.child,
    this.controller,
    super.key,
  });

  final DockingLayoutEngine dockingEngine;
  final Widget child;
  final TonaStudioController? controller;

  @override
  Widget build(BuildContext context) => child;
}

/// Interactive `6 dp` Draggable Zone Splitter with double-click reset (`Track AJ.1`).
class ZoneSplitterBar extends StatelessWidget {
  const ZoneSplitterBar({
    required this.splitterKey,
    required this.axis,
    required this.onDelta,
    required this.onDoubleTapReset,
    this.onDragStateChanged,
    super.key,
  });

  final Key splitterKey;
  final Axis axis;
  final ValueChanged<double> onDelta;
  final VoidCallback onDoubleTapReset;
  final ValueChanged<bool>? onDragStateChanged;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable:
          StudioThemeScope.maybeOf(context)?.themeManager ??
          Listenable.merge(const <Listenable?>[]),
      builder: (BuildContext context, _) {
        final studioTheme = StudioThemeScope.resolveEffective(context);
        final isVerticalBar = axis == Axis.horizontal;
        return MouseRegion(
          cursor:
              isVerticalBar
                  ? SystemMouseCursors.resizeLeftRight
                  : SystemMouseCursors.resizeUpDown,
          child: GestureDetector(
            key: splitterKey,
            behavior: HitTestBehavior.opaque,
            onDoubleTap: onDoubleTapReset,
            onHorizontalDragStart:
                isVerticalBar ? (_) => onDragStateChanged?.call(true) : null,
            onHorizontalDragUpdate:
                isVerticalBar
                    ? (DragUpdateDetails d) => onDelta(d.delta.dx)
                    : null,
            onHorizontalDragEnd:
                isVerticalBar ? (_) => onDragStateChanged?.call(false) : null,
            onHorizontalDragCancel:
                isVerticalBar ? () => onDragStateChanged?.call(false) : null,
            onVerticalDragStart:
                !isVerticalBar ? (_) => onDragStateChanged?.call(true) : null,
            onVerticalDragUpdate:
                !isVerticalBar
                    ? (DragUpdateDetails d) => onDelta(d.delta.dy)
                    : null,
            onVerticalDragEnd:
                !isVerticalBar ? (_) => onDragStateChanged?.call(false) : null,
            onVerticalDragCancel:
                !isVerticalBar ? () => onDragStateChanged?.call(false) : null,
            child: Container(
              width: isVerticalBar ? 6.0 : double.infinity,
              height: isVerticalBar ? double.infinity : 6.0,
              decoration: BoxDecoration(
                color: studioTheme.surface,
                border:
                    isVerticalBar
                        ? Border(
                          left: BorderSide(
                            color: studioTheme.divider,
                            width: 0.8,
                          ),
                          right: BorderSide(
                            color: studioTheme.divider,
                            width: 0.8,
                          ),
                        )
                        : Border(
                          top: BorderSide(
                            color: studioTheme.divider,
                            width: 0.8,
                          ),
                          bottom: BorderSide(
                            color: studioTheme.divider,
                            width: 0.8,
                          ),
                        ),
              ),
              alignment: Alignment.center,
              child: Container(
                key: Key(
                  'zone_splitter_grip_pill_${isVerticalBar ? "vertical" : "horizontal"}',
                ),
                width: isVerticalBar ? 4.0 : 28.0,
                height: isVerticalBar ? 28.0 : 4.0,
                decoration: BoxDecoration(
                  color: studioTheme.interactiveSurface,
                  borderRadius: BorderRadius.circular(2.0),
                  border: Border.all(color: studioTheme.divider, width: 0.8),
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}
