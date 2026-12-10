part of 'tona_zero_latency_tap.dart';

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
      final deferSingle = widget.deferSingleTap && widget.onTap != null;
      _doubleTapTimer = Timer(TonaZeroLatencyTap.doubleTapTimeout, () {
        _resetDoubleTapWindow();
        if (deferSingle && mounted) {
          widget.onTap?.call();
        }
      });
      _armedForDoubleTap = true;
      if (deferSingle) return;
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
