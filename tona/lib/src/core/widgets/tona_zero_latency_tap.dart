import 'dart:async';

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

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
  final bool inkResponse, autofocus, excludeFromSemantics;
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

class _TonaZeroLatencyTapState extends State<TonaZeroLatencyTap> {
  Timer? _doubleTapTimer;
  bool _armedForDoubleTap = false, _hasPrimaryFocus = false;
  FocusNode? _ownedFocusNode;

  FocusNode get _effectiveFocusNode =>
      widget.focusNode ??
      (_ownedFocusNode ??= FocusNode(debugLabel: 'tona_zlt'));

  void _onFocusChanged() {
    final focused = _effectiveFocusNode.hasPrimaryFocus;
    if (focused != _hasPrimaryFocus && mounted) {
      setState(() => _hasPrimaryFocus = focused);
    }
  }

  @override
  void initState() {
    super.initState();
    _effectiveFocusNode.addListener(_onFocusChanged);
    _hasPrimaryFocus = _effectiveFocusNode.hasPrimaryFocus;
  }

  @override
  void didUpdateWidget(covariant TonaZeroLatencyTap oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.focusNode != widget.focusNode) {
      oldWidget.focusNode?.removeListener(_onFocusChanged);
      if (widget.focusNode != null && _ownedFocusNode != null) {
        _ownedFocusNode!
          ..removeListener(_onFocusChanged)
          ..dispose();
        _ownedFocusNode = null;
      }
      _effectiveFocusNode.addListener(_onFocusChanged);
      _hasPrimaryFocus = _effectiveFocusNode.hasPrimaryFocus;
    }
  }

  void _resetDoubleTapWindow() {
    _doubleTapTimer?.cancel();
    _doubleTapTimer = null;
    _armedForDoubleTap = false;
  }

  @override
  void dispose() {
    _resetDoubleTapWindow();
    widget.focusNode?.removeListener(_onFocusChanged);
    _ownedFocusNode
      ?..removeListener(_onFocusChanged)
      ..dispose();
    super.dispose();
  }

  void _handleTap() {
    final doubleTap = widget.onDoubleTap;
    if (doubleTap != null) {
      if (_armedForDoubleTap && (_doubleTapTimer?.isActive ?? false)) {
        _resetDoubleTapWindow();
        doubleTap();
        return;
      }
      _resetDoubleTapWindow();
      _doubleTapTimer = Timer(
        TonaZeroLatencyTap.doubleTapTimeout,
        _resetDoubleTapWindow,
      );
      _armedForDoubleTap = true;
    }
    widget.onTap?.call();
  }

  KeyEventResult _handleKeyEvent(FocusNode node, KeyEvent event) {
    if (!node.hasPrimaryFocus || widget.onTap == null) {
      return KeyEventResult.ignored;
    }
    final hw = HardwareKeyboard.instance;
    if (hw.isControlPressed || hw.isMetaPressed || hw.isAltPressed) {
      return KeyEventResult.ignored;
    }
    final key = event.logicalKey;
    final isActivate =
        key == LogicalKeyboardKey.enter ||
        key == LogicalKeyboardKey.numpadEnter ||
        key == LogicalKeyboardKey.space;
    if (!isActivate) return KeyEventResult.ignored;
    if (event is KeyDownEvent) widget.onTap?.call();
    return KeyEventResult.handled;
  }

  Widget _buildGestureCore(GestureTapCallback? effectiveOnTap) =>
      widget.inkResponse
          ? InkWell(
            key: widget.gestureKey,
            onTap: effectiveOnTap,
            onTapDown: widget.onTapDown,
            onTapUp: widget.onTapUp,
            onTapCancel: widget.onTapCancel,
            onSecondaryTap: widget.onSecondaryTap,
            onSecondaryTapDown: widget.onSecondaryTapDown,
            onSecondaryTapUp: widget.onSecondaryTapUp,
            onSecondaryTapCancel: widget.onSecondaryTapCancel,
            onLongPress: widget.onLongPress,
            onHover: widget.onHover,
            onHighlightChanged: widget.onHighlightChanged,
            borderRadius: widget.borderRadius,
            customBorder: widget.customBorder,
            hoverColor: widget.hoverColor,
            splashColor: widget.splashColor,
            highlightColor: widget.highlightColor,
            focusColor: widget.focusColor,
            canRequestFocus: false,
            mouseCursor: widget.mouseCursor,
            excludeFromSemantics: true,
            child: widget.child,
          )
          : GestureDetector(
            key: widget.gestureKey,
            onTap: effectiveOnTap,
            onTapDown: widget.onTapDown,
            onTapUp: widget.onTapUp,
            onTapCancel: widget.onTapCancel,
            onSecondaryTap: widget.onSecondaryTap,
            onSecondaryTapDown: widget.onSecondaryTapDown,
            onSecondaryTapUp: widget.onSecondaryTapUp,
            onSecondaryTapCancel: widget.onSecondaryTapCancel,
            onLongPress: widget.onLongPress,
            onHorizontalDragStart: widget.onHorizontalDragStart,
            onHorizontalDragUpdate: widget.onHorizontalDragUpdate,
            onHorizontalDragEnd: widget.onHorizontalDragEnd,
            onHorizontalDragCancel: widget.onHorizontalDragCancel,
            onVerticalDragStart: widget.onVerticalDragStart,
            onVerticalDragUpdate: widget.onVerticalDragUpdate,
            onVerticalDragEnd: widget.onVerticalDragEnd,
            onVerticalDragCancel: widget.onVerticalDragCancel,
            onPanStart: widget.onPanStart,
            onPanUpdate: widget.onPanUpdate,
            onPanEnd: widget.onPanEnd,
            onPanCancel: widget.onPanCancel,
            behavior: widget.behavior,
            dragStartBehavior: widget.dragStartBehavior,
            excludeFromSemantics: true,
            child: widget.child,
          );

  @override
  Widget build(BuildContext context) {
    final isActivatable = widget.onTap != null;
    final effectiveOnTap =
        (isActivatable || widget.onDoubleTap != null) ? _handleTap : null;
    final showFocusTone = _hasPrimaryFocus && isActivatable;
    final Widget focusable = Actions(
      actions: <Type, Action<Intent>>{
        if (isActivatable)
          ActivateIntent: CallbackAction<ActivateIntent>(
            onInvoke: (_) => widget.onTap?.call(),
          ),
        if (isActivatable)
          ButtonActivateIntent: CallbackAction<ButtonActivateIntent>(
            onInvoke: (_) => widget.onTap?.call(),
          ),
      },
      child: Focus(
        focusNode: _effectiveFocusNode,
        autofocus: widget.autofocus,
        canRequestFocus: isActivatable,
        onKeyEvent: _handleKeyEvent,
        child: DecoratedBox(
          position: DecorationPosition.foreground,
          decoration:
              showFocusTone
                  ? BoxDecoration(
                    color:
                        widget.focusColor ??
                        TonaZeroLatencyTap.defaultFocusHighlight,
                    borderRadius:
                        widget.borderRadius ?? BorderRadius.circular(5.0),
                  )
                  : const BoxDecoration(),
          child: _buildGestureCore(effectiveOnTap),
        ),
      ),
    );
    if (widget.excludeFromSemantics) return focusable;
    return Semantics(
      button: isActivatable,
      enabled: effectiveOnTap != null,
      focusable: isActivatable ? true : null,
      focused: isActivatable ? _hasPrimaryFocus : null,
      label: widget.semanticLabel,
      onTap: widget.onTap,
      onLongPress: widget.onLongPress,
      child: focusable,
    );
  }
}
