import 'dart:async';

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

part 'tona_zero_latency_tap_state_part.dart';

/// Shared zero-latency single-tap + `< 300 ms` double-tap gesture wrapper with
/// keyboard `Tab` focus traversal, `Enter`/`Space` activation, and button semantics.
class TonaZeroLatencyTap extends StatefulWidget {
  TonaZeroLatencyTap({
    Key? key,
    this.gestureKey,
    this.inkResponse = false,
    this.onTap,
    this.onDoubleTap,
    this.onTapDown,
    this.onTapUp,
    this.onTapCancel,
    this.onSecondaryTap,
    this.onSecondaryTapDown,
    this.onSecondaryTapUp,
    this.onSecondaryTapCancel,
    this.onLongPress,
    this.onHorizontalDragStart,
    this.onHorizontalDragUpdate,
    this.onHorizontalDragEnd,
    this.onHorizontalDragCancel,
    this.onVerticalDragStart,
    this.onVerticalDragUpdate,
    this.onVerticalDragEnd,
    this.onVerticalDragCancel,
    this.onPanStart,
    this.onPanUpdate,
    this.onPanEnd,
    this.onPanCancel,
    this.onHover,
    this.onHighlightChanged,
    this.behavior,
    this.dragStartBehavior = DragStartBehavior.start,
    this.borderRadius,
    this.customBorder,
    this.hoverColor,
    this.splashColor,
    this.highlightColor,
    this.focusColor,
    this.focusNode,
    this.autofocus = false,
    this.deferSingleTap = false,
    this.mouseCursor,
    this.semanticLabel,
    this.excludeFromSemantics = false,
    this.child,
  }) : super(
         key:
             key ??
             (gestureKey != null
                 ? ValueKey<Object>(('tona_zlt', gestureKey))
                 : null),
       );

  TonaZeroLatencyTap.gesture({
    Key? key,
    this.gestureKey,
    this.onTap,
    this.onDoubleTap,
    this.onTapDown,
    this.onTapUp,
    this.onTapCancel,
    this.onSecondaryTap,
    this.onSecondaryTapDown,
    this.onSecondaryTapUp,
    this.onSecondaryTapCancel,
    this.onLongPress,
    this.onHorizontalDragStart,
    this.onHorizontalDragUpdate,
    this.onHorizontalDragEnd,
    this.onHorizontalDragCancel,
    this.onVerticalDragStart,
    this.onVerticalDragUpdate,
    this.onVerticalDragEnd,
    this.onVerticalDragCancel,
    this.onPanStart,
    this.onPanUpdate,
    this.onPanEnd,
    this.onPanCancel,
    this.behavior,
    this.dragStartBehavior = DragStartBehavior.start,
    this.borderRadius,
    this.focusColor,
    this.focusNode,
    this.autofocus = false,
    this.deferSingleTap = false,
    this.semanticLabel,
    this.excludeFromSemantics = false,
    this.child,
  }) : inkResponse = false,
       onHover = null,
       onHighlightChanged = null,
       customBorder = null,
       hoverColor = null,
       splashColor = null,
       highlightColor = null,
       mouseCursor = null,
       super(
         key:
             key ??
             (gestureKey != null
                 ? ValueKey<Object>(('tona_zlt', gestureKey))
                 : null),
       );

  TonaZeroLatencyTap.ink({
    Key? key,
    this.gestureKey,
    this.onTap,
    this.onDoubleTap,
    this.onTapDown,
    this.onTapUp,
    this.onTapCancel,
    this.onSecondaryTap,
    this.onSecondaryTapDown,
    this.onSecondaryTapUp,
    this.onSecondaryTapCancel,
    this.onLongPress,
    this.onHover,
    this.onHighlightChanged,
    this.borderRadius,
    this.customBorder,
    this.hoverColor,
    this.splashColor,
    this.highlightColor,
    this.focusColor,
    this.focusNode,
    this.autofocus = false,
    this.deferSingleTap = false,
    this.mouseCursor,
    this.semanticLabel,
    this.excludeFromSemantics = false,
    this.child,
  }) : inkResponse = true,
       onHorizontalDragStart = null,
       onHorizontalDragUpdate = null,
       onHorizontalDragEnd = null,
       onHorizontalDragCancel = null,
       onVerticalDragStart = null,
       onVerticalDragUpdate = null,
       onVerticalDragEnd = null,
       onVerticalDragCancel = null,
       onPanStart = null,
       onPanUpdate = null,
       onPanEnd = null,
       onPanCancel = null,
       behavior = null,
       dragStartBehavior = DragStartBehavior.start,
       super(
         key:
             key ??
             (gestureKey != null
                 ? ValueKey<Object>(('tona_zlt', gestureKey))
                 : null),
       );

  static const Duration doubleTapTimeout = Duration(milliseconds: 300);
  static const Color defaultFocusHighlight = Color(0x2238BDF8);

  final Key? gestureKey;
  final bool inkResponse, autofocus, deferSingleTap, excludeFromSemantics;
  final GestureTapCallback? onTap, onDoubleTap, onSecondaryTap;
  final GestureTapDownCallback? onTapDown, onSecondaryTapDown;
  final GestureTapUpCallback? onTapUp, onSecondaryTapUp;
  final GestureTapCancelCallback? onTapCancel, onSecondaryTapCancel;
  final GestureLongPressCallback? onLongPress;
  final GestureDragStartCallback? onHorizontalDragStart,
      onVerticalDragStart,
      onPanStart;
  final GestureDragUpdateCallback? onHorizontalDragUpdate,
      onVerticalDragUpdate,
      onPanUpdate;
  final GestureDragEndCallback? onHorizontalDragEnd,
      onVerticalDragEnd,
      onPanEnd;
  final GestureDragCancelCallback? onHorizontalDragCancel,
      onVerticalDragCancel,
      onPanCancel;
  final ValueChanged<bool>? onHover, onHighlightChanged;
  final HitTestBehavior? behavior;
  final DragStartBehavior dragStartBehavior;
  final BorderRadius? borderRadius;
  final ShapeBorder? customBorder;
  final Color? hoverColor, splashColor, highlightColor, focusColor;
  final FocusNode? focusNode;
  final MouseCursor? mouseCursor;
  final String? semanticLabel;
  final Widget? child;

  @override
  State<TonaZeroLatencyTap> createState() => _TonaZeroLatencyTapState();
}
