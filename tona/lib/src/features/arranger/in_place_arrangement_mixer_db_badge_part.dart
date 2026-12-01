part of 'in_place_arrangement_mixer.dart';

/// Reusable borderless dB readout badge supporting single-tap / `Ctrl+Click` inline
/// numeric dB entry (`-6db`, `-12.5`, `0`, `-inf`) and double-tap unity reset (`M41.2`).
class TactileInlineDbBadge extends StatefulWidget {
  const TactileInlineDbBadge({
    super.key,
    required this.badgeKey,
    required this.volumeDb,
    required this.studioTheme,
    required this.onSubmittedDb,
    this.onDoubleTapReset,
    this.textKey,
    this.entryController,
    this.minDb = -60.0,
    this.maxDb = 6.0,
    this.floorDbThreshold = -59.5,
    this.width = 54.0,
    this.height = 16.0,
    this.textColor,
    this.spaceBeforeUnit = true,
    this.letterSpacing = 0.0,
  });

  final Key badgeKey;
  final Key? textKey;
  final TactileLogFaderEntryController? entryController;
  final double volumeDb;
  final StudioThemeData studioTheme;
  final ValueChanged<double> onSubmittedDb;
  final VoidCallback? onDoubleTapReset;
  final double minDb;
  final double maxDb;
  final double floorDbThreshold;
  final double width;
  final double height;
  final Color? textColor;
  final bool spaceBeforeUnit;
  final double letterSpacing;

  @override
  State<TactileInlineDbBadge> createState() => _TactileInlineDbBadgeState();
}

class _TactileInlineDbBadgeState extends State<TactileInlineDbBadge> {
  bool _isEditing = false;
  bool _hadFocus = false;
  bool _hasTypedSinceOpen = false;
  Duration? _editOpenedStamp;
  late final TextEditingController _textController;
  late final FocusNode _focusNode;

  @override
  void initState() {
    super.initState();
    _textController = TextEditingController();
    _focusNode = FocusNode(onKeyEvent: _handleEditKeyEvent)
      ..addListener(_handleFocusChanged);
    widget.entryController?.bind(_startEditing);
  }

  KeyEventResult _handleEditKeyEvent(FocusNode node, KeyEvent event) {
    if (event is KeyDownEvent &&
        event.logicalKey == LogicalKeyboardKey.escape) {
      _isEditing = false;
      _hadFocus = false;
      _editOpenedStamp = null;
      if (mounted) setState(() {});
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  @override
  void didUpdateWidget(covariant TactileInlineDbBadge oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.entryController != widget.entryController) {
      oldWidget.entryController?.unbind(_startEditing);
      widget.entryController?.bind(_startEditing);
    }
  }

  @override
  void dispose() {
    widget.entryController?.unbind(_startEditing);
    _focusNode.removeListener(_handleFocusChanged);
    _focusNode.dispose();
    _textController.dispose();
    super.dispose();
  }

  void _handleFocusChanged() {
    if (_focusNode.hasFocus) {
      _hadFocus = true;
    } else if (_hadFocus && _isEditing) {
      _hadFocus = false;
      _submitText(_textController.text);
    }
  }

  String _formattedLabel() {
    final unitSep = widget.spaceBeforeUnit ? ' dB' : 'dB';
    if (widget.volumeDb <= widget.floorDbThreshold) {
      return '-inf$unitSep';
    }
    final sign = widget.volumeDb > 0.0 ? '+' : '';
    return '$sign${widget.volumeDb.toStringAsFixed(1)}$unitSep';
  }

  void _startEditing([Duration? stamp]) {
    final seed =
        widget.volumeDb <= widget.floorDbThreshold
            ? '-inf'
            : widget.volumeDb.toStringAsFixed(1);
    _hadFocus = false;
    _hasTypedSinceOpen = false;
    _editOpenedStamp = stamp;
    setState(() {
      _isEditing = true;
      _textController.text = seed;
      _textController.selection = TextSelection(
        baseOffset: 0,
        extentOffset: seed.length,
      );
    });
    _focusNode.requestFocus();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && _isEditing && !_focusNode.hasFocus) {
        _focusNode.requestFocus();
      }
    });
  }

  void _submitText(String raw) {
    if (!_isEditing) return;
    _isEditing = false;
    _hadFocus = false;
    try {
      final parsed = TactileLogFader.parseDbValueInput(
        raw,
        minDb: widget.minDb,
        maxDb: widget.maxDb,
      );
      widget.onSubmittedDb(parsed);
    } on FormatException catch (e) {
      debugPrint('TactileInlineDbBadge parseDbValueInput failed: $e');
    } finally {
      if (mounted) setState(() {});
    }
  }

  @override
  Widget build(BuildContext context) {
    final resolvedTextCol =
        widget.textColor ?? widget.studioTheme.secondaryText;
    final editH = widget.height < 18.0 ? 18.0 : widget.height;
    if (_isEditing) {
      return Listener(
        onPointerDown: (PointerDownEvent e) {
          if (e.buttons != 0 && (e.buttons & kPrimaryMouseButton) == 0) {
            return;
          }
          final openedAt = _editOpenedStamp;
          if (!_hasTypedSinceOpen &&
              openedAt != null &&
              e.timeStamp - openedAt <= TonaZeroLatencyTap.doubleTapTimeout) {
            setState(() {
              _isEditing = false;
              _hadFocus = false;
              _editOpenedStamp = null;
            });
            if (TactileLogFader.activeDefaultDoubleClickReset) {
              widget.onDoubleTapReset?.call();
            }
          }
        },
        child: StudioTextInputRegion(
          child: Container(
            key: widget.badgeKey,
            width: widget.width,
            height: editH,
            decoration: BoxDecoration(
              color: widget.studioTheme.card,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(
                color: widget.studioTheme.accentCyan.withValues(alpha: 0.75),
                width: 0.8,
              ),
            ),
            alignment: Alignment.center,
            child: Focus(
              onKeyEvent: (FocusNode node, KeyEvent event) {
                if (event is KeyDownEvent &&
                    event.logicalKey == LogicalKeyboardKey.escape) {
                  setState(() {
                    _isEditing = false;
                    _hadFocus = false;
                    _editOpenedStamp = null;
                  });
                  return KeyEventResult.handled;
                }
                return KeyEventResult.ignored;
              },
              child: TextField(
                controller: _textController,
                focusNode: _focusNode,
                selectionControls: EmptyTextSelectionControls(),
                autofocus: true,
                textAlign: TextAlign.center,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight: FontWeight.w700,
                  color: widget.studioTheme.primaryText,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
                cursorColor: widget.studioTheme.accentCyan,
                decoration: const InputDecoration(
                  isDense: true,
                  contentPadding: EdgeInsets.symmetric(
                    horizontal: 2.0,
                    vertical: 1.0,
                  ),
                  border: InputBorder.none,
                ),
                onChanged: (_) => _hasTypedSinceOpen = true,
                textInputAction: TextInputAction.done,
                onSubmitted: _submitText,
              ),
            ),
          ),
        ),
      );
    }

    return SizedBox(
      width: widget.width,
      child: Listener(
        onPointerDown: (PointerDownEvent e) {
          _editOpenedStamp =
              (e.buttons == 0 || (e.buttons & kPrimaryMouseButton) != 0)
                  ? e.timeStamp
                  : null;
        },
        child: TonaZeroLatencyTap(
          behavior: HitTestBehavior.opaque,
          onTap: () => _startEditing(_editOpenedStamp),
          onDoubleTap: () {
            if (TactileLogFader.activeDefaultDoubleClickReset) {
              widget.onDoubleTapReset?.call();
            }
          },
          onSecondaryTapUp: (_) {
            if (!MidiLearnManager.instance.isLearnModeActive) {
              _startEditing();
            }
          },
          child: MouseRegion(
            cursor: SystemMouseCursors.click,
            child: Container(
              key: widget.badgeKey,
              height: widget.height,
              padding: const EdgeInsets.symmetric(horizontal: 2.0),
              decoration: BoxDecoration(
                color: Colors.transparent,
                borderRadius: BorderRadius.circular(5.0),
                border: Border.all(color: Colors.transparent, width: 0.8),
              ),
              alignment: Alignment.center,
              child: Text(
                _formattedLabel(),
                key: widget.textKey,
                maxLines: 1,
                softWrap: false,
                overflow: TextOverflow.clip,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.0,
                  letterSpacing: widget.letterSpacing,
                  fontWeight: FontWeight.w700,
                  color: resolvedTextCol,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

TextStyle _compactStripMonoStyle(
  Color color, {
  FontWeight fontWeight = FontWeight.w700,
}) => TextStyle(
  fontFamily: AppConstants.monoFontFamily,
  fontSize: 10.0,
  height: 1.0,
  fontWeight: fontWeight,
  color: color,
  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
);

BoxDecoration _compactStripClearDeco() => BoxDecoration(
  color: Colors.transparent,
  borderRadius: BorderRadius.circular(5.0),
  border: Border.all(color: Colors.transparent, width: 0.8),
);

Element? _findEnclosingColumnElement(BuildContext context) {
  Element? columnEl;
  context.visitAncestorElements((Element ancestor) {
    if (ancestor.widget is Column) {
      columnEl = ancestor;
      return false;
    }
    return true;
  });
  return columnEl;
}

CompactTactileVerticalFader? _findSiblingFaderInColumn(BuildContext context) {
  final columnEl = _findEnclosingColumnElement(context);
  if (columnEl == null) return null;
  CompactTactileVerticalFader? found;
  void visit(Element el) {
    if (found != null) return;
    final w = el.widget;
    if (w is CompactTactileVerticalFader) {
      found = w;
      return;
    }
    el.visitChildren(visit);
  }

  columnEl.visitChildren(visit);
  return found;
}

bool _openSiblingCompactDbBadgeInColumn(BuildContext context) {
  final columnEl = _findEnclosingColumnElement(context);
  if (columnEl == null) return false;
  _CompactTactileStripDbBadgeState? foundState;
  void visit(Element el) {
    if (foundState != null) return;
    if (el is StatefulElement && el.state is _CompactTactileStripDbBadgeState) {
      foundState = el.state as _CompactTactileStripDbBadgeState;
      return;
    }
    el.visitChildren(visit);
  }

  columnEl.visitChildren(visit);
  if (foundState != null) {
    foundState!._startEditing();
    return true;
  }
  return false;
}

/// Compact vertical channel fader used in mobile/compact mixer strips, honoring
/// [TactileLogFader.activeDefaultDoubleClickReset], `Ctrl+Click`/right-click dB entry,
/// and `Shift` `0.1x` fine adjustment.
class CompactTactileVerticalFader extends StatefulWidget {
  const CompactTactileVerticalFader({
    super.key,
    required this.volumeDb,
    required this.readVolumeDb,
    required this.peakLevel,
    required this.width,
    required this.accentColor,
    required this.studioTheme,
    required this.onChanged,
    required this.onChangeEnd,
    required this.onReset,
  });

  final double volumeDb, peakLevel, width;
  final double Function() readVolumeDb;
  final Color accentColor;
  final StudioThemeData studioTheme;
  final ValueChanged<double> onChanged;
  final VoidCallback onChangeEnd, onReset;

  @override
  State<CompactTactileVerticalFader> createState() =>
      _CompactTactileVerticalFaderState();
}

class _CompactTactileVerticalFaderState
    extends State<CompactTactileVerticalFader> {
  static const double _kMinDb = -60.0;
  static const double _kMaxDb = 6.0;
  bool _primaryDown = false;
  bool _ctrlClickPending = false;
  bool _hasDragged = false;
  bool _isInlineEditing = false;
  bool _hadFocus = false;
  late final TextEditingController _textController;
  late final FocusNode _focusNode;

  @override
  void initState() {
    super.initState();
    _textController = TextEditingController();
    _focusNode = FocusNode(onKeyEvent: _handleEditKeyEvent)
      ..addListener(_handleFocusChanged);
  }

  @override
  void dispose() {
    _focusNode.removeListener(_handleFocusChanged);
    _focusNode.dispose();
    _textController.dispose();
    super.dispose();
  }

  KeyEventResult _handleEditKeyEvent(FocusNode node, KeyEvent event) {
    if (event is KeyDownEvent &&
        event.logicalKey == LogicalKeyboardKey.escape) {
      _isInlineEditing = false;
      _hadFocus = false;
      if (mounted) setState(() {});
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  void _handleFocusChanged() {
    if (_focusNode.hasFocus) {
      _hadFocus = true;
    } else if (_hadFocus && _isInlineEditing) {
      _hadFocus = false;
      _submitStandaloneDb(_textController.text);
    }
  }

  void _openEntry() {
    if (_openSiblingCompactDbBadgeInColumn(context)) return;
    final seed =
        widget.volumeDb <= -59.5 ? '-inf' : widget.volumeDb.toStringAsFixed(1);
    _hadFocus = false;
    setState(() {
      _isInlineEditing = true;
      _textController.text = seed;
      _textController.selection = TextSelection(
        baseOffset: 0,
        extentOffset: seed.length,
      );
    });
    _focusNode.requestFocus();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && _isInlineEditing && !_focusNode.hasFocus) {
        _focusNode.requestFocus();
      }
    });
  }

  void _submitStandaloneDb(String raw) {
    if (!_isInlineEditing) return;
    _isInlineEditing = false;
    _hadFocus = false;
    try {
      final parsed = TactileLogFader.parseDbValueInput(
        raw,
        minDb: _kMinDb,
        maxDb: _kMaxDb,
      );
      widget.onChanged(parsed);
      widget.onChangeEnd();
    } on FormatException catch (e) {
      debugPrint('CompactTactileVerticalFader parseDbValueInput failed: $e');
    } finally {
      if (mounted) setState(() {});
    }
  }

  @override
  Widget build(BuildContext context) {
    final norm = TactileLogFader.dbToNormalizedTravel(
      widget.volumeDb,
      minDb: _kMinDb,
      maxDb: _kMaxDb,
    );
    String fmtDb(double db) =>
        db <= _kMinDb + 0.5
            ? '-inf dB'
            : '${db > 0 ? '+' : ''}${db.toStringAsFixed(1)} dB';
    final incDb = (widget.volumeDb + 1.0).clamp(_kMinDb, _kMaxDb);
    final decDb = (widget.volumeDb - 1.0).clamp(_kMinDb, _kMaxDb);
    return Semantics(
      slider: true,
      label: 'Channel fader',
      value: fmtDb(widget.volumeDb),
      increasedValue: fmtDb(incDb),
      decreasedValue: fmtDb(decDb),
      onIncrease: () {
        widget.onChanged((widget.readVolumeDb() + 1.0).clamp(_kMinDb, _kMaxDb));
        widget.onChangeEnd();
      },
      onDecrease: () {
        widget.onChanged((widget.readVolumeDb() - 1.0).clamp(_kMinDb, _kMaxDb));
        widget.onChangeEnd();
      },
      child: LayoutBuilder(
        builder: (BuildContext context, BoxConstraints box) {
          final trackH =
              box.maxHeight.isFinite && box.maxHeight > 24.0
                  ? box.maxHeight
                  : 96.0;
          final travel = (trackH - 16.0).clamp(1.0, 1200.0);
          final capTop = ((1.0 - norm) * travel).clamp(0.0, travel);
          final unityTop = ((1.0 - 0.78) * travel).clamp(0.0, travel);
          final meterNorm = TactileLogFader.linearAmplitudeToMeterTravel(
            widget.peakLevel,
            minDb: _kMinDb,
            maxDb: _kMaxDb,
          );
          final meterH = (meterNorm * (trackH - 8.0)).clamp(0.0, trackH - 8.0);
          return Listener(
            behavior: HitTestBehavior.opaque,
            onPointerDown: (PointerDownEvent e) {
              if (e.buttons != 0 && (e.buttons & kPrimaryMouseButton) == 0) {
                _primaryDown = false;
                _ctrlClickPending = false;
                return;
              }
              _primaryDown = true;
              _hasDragged = false;
              _ctrlClickPending = HardwareKeyboard.instance.isControlPressed;
            },
            onPointerUp: (_) {
              if (_ctrlClickPending && !_hasDragged) {
                _ctrlClickPending = false;
                _primaryDown = false;
                _openEntry();
                return;
              }
              _ctrlClickPending = false;
              _primaryDown = false;
            },
            onPointerCancel: (_) {
              _ctrlClickPending = false;
              _primaryDown = false;
            },
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              supportedDevices:
                  TactileLogFader.activeDefaultEnableTouchGestures
                      ? null
                      : const <PointerDeviceKind>{
                        PointerDeviceKind.mouse,
                        PointerDeviceKind.trackpad,
                        PointerDeviceKind.stylus,
                        PointerDeviceKind.invertedStylus,
                      },
              onDoubleTap: () {
                if (TactileLogFader.activeDefaultDoubleClickReset) {
                  widget.onReset();
                }
              },
              onSecondaryTapUp: (_) {
                if (!MidiLearnManager.instance.isLearnModeActive) {
                  _openEntry();
                }
              },
              onVerticalDragUpdate: (DragUpdateDetails d) {
                if (!_primaryDown || _isInlineEditing) return;
                _hasDragged = true;
                final fine =
                    HardwareKeyboard.instance.isShiftPressed ? 0.1 : 1.0;
                final deltaDb =
                    -(d.delta.dy / travel) * (_kMaxDb - _kMinDb) * fine;
                widget.onChanged(
                  (widget.readVolumeDb() + deltaDb).clamp(_kMinDb, _kMaxDb),
                );
              },
              onVerticalDragEnd: (_) {
                if (_hasDragged) {
                  _hasDragged = false;
                  widget.onChangeEnd();
                }
              },
              child: Container(
                width: widget.width,
                height: trackH,
                decoration: BoxDecoration(
                  color: widget.studioTheme.card,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(
                    color: widget.studioTheme.divider,
                    width: 0.8,
                  ),
                ),
                child: Stack(
                  alignment: Alignment.topCenter,
                  children: <Widget>[
                    Positioned(
                      top: unityTop + 6.0,
                      left: 3.0,
                      right: 3.0,
                      child: Container(
                        height: 0.8,
                        color: widget.studioTheme.divider,
                      ),
                    ),
                    Positioned(
                      top: 6.0,
                      bottom: 6.0,
                      child: Container(
                        width: 4.0,
                        decoration: BoxDecoration(
                          color: widget.studioTheme.interactiveSurface,
                          borderRadius: BorderRadius.circular(5.0),
                        ),
                      ),
                    ),
                    Positioned(
                      bottom: 4.0,
                      right: 4.0,
                      child: Container(
                        width: 3.0,
                        height: meterH,
                        decoration: BoxDecoration(
                          color:
                              widget.peakLevel > 1.0
                                  ? widget.studioTheme.meterRed
                                  : (widget.peakLevel > 0.5
                                      ? widget.studioTheme.meterYellow
                                      : widget.studioTheme.meterGreen),
                          borderRadius: BorderRadius.circular(5.0),
                        ),
                      ),
                    ),
                    Positioned(
                      top: capTop + 2.0,
                      left: 4.0,
                      right: 4.0,
                      child: Container(
                        height: 12.0,
                        decoration: BoxDecoration(
                          color: widget.studioTheme.interactiveSurface,
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(
                            color: widget.accentColor,
                            width: 0.8,
                          ),
                        ),
                      ),
                    ),
                    if (_isInlineEditing)
                      Center(
                        child: StudioTextInputRegion(
                          child: SizedBox(
                            width: widget.width - 2.0,
                            height: 18.0,
                            child: TextField(
                              controller: _textController,
                              focusNode: _focusNode,
                              selectionControls: EmptyTextSelectionControls(),
                              autofocus: true,
                              textAlign: TextAlign.center,
                              style: _compactStripMonoStyle(
                                widget.studioTheme.primaryText,
                              ),
                              cursorColor: widget.accentColor,
                              decoration: const InputDecoration(
                                isDense: true,
                                contentPadding: EdgeInsets.symmetric(
                                  horizontal: 1.0,
                                  vertical: 1.0,
                                ),
                                border: InputBorder.none,
                              ),
                              textInputAction: TextInputAction.done,
                              onSubmitted: _submitStandaloneDb,
                            ),
                          ),
                        ),
                      ),
                  ],
                ),
              ),
            ),
          );
        },
      ),
    );
  }
}

/// Compact dB readout badge for mobile mixer strips supporting tap / `Ctrl+Click` /
/// right-click inline numeric dB entry and double-tap unity reset (`M41.2`).
class CompactTactileStripDbBadge extends StatefulWidget {
  const CompactTactileStripDbBadge({
    super.key,
    required this.badgeKey,
    required this.volumeDb,
    required this.studioTheme,
    required this.onDoubleTap,
    this.onSubmittedDb,
    this.minDb = -60.0,
    this.maxDb,
  });

  final Key badgeKey;
  final double volumeDb;
  final StudioThemeData studioTheme;
  final VoidCallback onDoubleTap;
  final ValueChanged<double>? onSubmittedDb;
  final double minDb;
  final double? maxDb;

  @override
  State<CompactTactileStripDbBadge> createState() =>
      _CompactTactileStripDbBadgeState();
}

class _CompactTactileStripDbBadgeState
    extends State<CompactTactileStripDbBadge> {
  bool _isEditing = false;
  bool _hadFocus = false;
  bool _hasTypedSinceOpen = false;
  Duration? _editOpenedStamp;
  late final TextEditingController _textController;
  late final FocusNode _focusNode;

  double get _effectiveMaxDb =>
      widget.maxDb ??
      (widget.badgeKey == const Key('in_place_fader_db_badge_master')
          ? 12.0
          : 6.0);

  @override
  void initState() {
    super.initState();
    _textController = TextEditingController();
    _focusNode = FocusNode(onKeyEvent: _handleEditKeyEvent)
      ..addListener(_handleFocusChanged);
  }

  @override
  void dispose() {
    _focusNode.removeListener(_handleFocusChanged);
    _focusNode.dispose();
    _textController.dispose();
    super.dispose();
  }

  KeyEventResult _handleEditKeyEvent(FocusNode node, KeyEvent event) {
    if (event is KeyDownEvent &&
        event.logicalKey == LogicalKeyboardKey.escape) {
      _isEditing = false;
      _hadFocus = false;
      _editOpenedStamp = null;
      if (mounted) setState(() {});
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  void _handleFocusChanged() {
    if (_focusNode.hasFocus) {
      _hadFocus = true;
    } else if (_hadFocus && _isEditing) {
      _hadFocus = false;
      _submitText(_textController.text);
    }
  }

  void _startEditing([Duration? stamp]) {
    final seed =
        widget.volumeDb <= -59.5 ? '-inf' : widget.volumeDb.toStringAsFixed(1);
    _hadFocus = false;
    _hasTypedSinceOpen = false;
    _editOpenedStamp = stamp;
    setState(() {
      _isEditing = true;
      _textController.text = seed;
      _textController.selection = TextSelection(
        baseOffset: 0,
        extentOffset: seed.length,
      );
    });
    _focusNode.requestFocus();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && _isEditing && !_focusNode.hasFocus) {
        _focusNode.requestFocus();
      }
    });
  }

  void _submitText(String raw) {
    if (!_isEditing) return;
    _isEditing = false;
    _hadFocus = false;
    try {
      final parsed = TactileLogFader.parseDbValueInput(
        raw,
        minDb: widget.minDb,
        maxDb: _effectiveMaxDb,
      );
      if (widget.onSubmittedDb != null) {
        widget.onSubmittedDb!(parsed);
      } else {
        final siblingFader = _findSiblingFaderInColumn(context);
        if (siblingFader != null) {
          siblingFader.onChanged(parsed);
          siblingFader.onChangeEnd();
        }
      }
    } on FormatException catch (e) {
      debugPrint('CompactTactileStripDbBadge parseDbValueInput failed: $e');
    } finally {
      if (mounted) setState(() {});
    }
  }

  @override
  Widget build(BuildContext context) {
    if (_isEditing) {
      return Listener(
        onPointerDown: (PointerDownEvent e) {
          if (e.buttons != 0 && (e.buttons & kPrimaryMouseButton) == 0) {
            return;
          }
          final openedAt = _editOpenedStamp;
          if (!_hasTypedSinceOpen &&
              openedAt != null &&
              e.timeStamp - openedAt <= TonaZeroLatencyTap.doubleTapTimeout) {
            setState(() {
              _isEditing = false;
              _hadFocus = false;
              _editOpenedStamp = null;
            });
            if (TactileLogFader.activeDefaultDoubleClickReset) {
              widget.onDoubleTap();
            }
          }
        },
        child: StudioTextInputRegion(
          child: Container(
            key: widget.badgeKey,
            width: 46.0,
            height: 18.0,
            decoration: BoxDecoration(
              color: widget.studioTheme.card,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(
                color: widget.studioTheme.accentCyan.withValues(alpha: 0.75),
                width: 0.8,
              ),
            ),
            alignment: Alignment.center,
            child: TextField(
              controller: _textController,
              focusNode: _focusNode,
              selectionControls: EmptyTextSelectionControls(),
              autofocus: true,
              textAlign: TextAlign.center,
              style: _compactStripMonoStyle(widget.studioTheme.primaryText),
              cursorColor: widget.studioTheme.accentCyan,
              decoration: const InputDecoration(
                isDense: true,
                contentPadding: EdgeInsets.symmetric(
                  horizontal: 2.0,
                  vertical: 1.0,
                ),
                border: InputBorder.none,
              ),
              onChanged: (_) => _hasTypedSinceOpen = true,
              textInputAction: TextInputAction.done,
              onSubmitted: _submitText,
            ),
          ),
        ),
      );
    }

    final text =
        widget.volumeDb <= -59.5
            ? '-inf'
            : '${widget.volumeDb >= 0.0 ? '+' : ''}${widget.volumeDb.toStringAsFixed(1)}';
    return Listener(
      onPointerDown: (PointerDownEvent e) {
        _editOpenedStamp =
            (e.buttons == 0 || (e.buttons & kPrimaryMouseButton) != 0)
                ? e.timeStamp
                : null;
      },
      child: TonaZeroLatencyTap(
        behavior: HitTestBehavior.opaque,
        onTap: () => _startEditing(_editOpenedStamp),
        onDoubleTap: () {
          if (TactileLogFader.activeDefaultDoubleClickReset) {
            widget.onDoubleTap();
          }
        },
        onSecondaryTapUp: (_) {
          if (!MidiLearnManager.instance.isLearnModeActive) {
            _startEditing();
          }
        },
        child: Container(
          key: widget.badgeKey,
          height: 16.0,
          padding: const EdgeInsets.symmetric(horizontal: 3.5),
          decoration: _compactStripClearDeco(),
          child: Center(
            widthFactor: 1.0,
            child: Text(
              text,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: _compactStripMonoStyle(widget.studioTheme.secondaryText),
            ),
          ),
        ),
      ),
    );
  }
}

/// Compact borderless label badge with optional leading color dot for mobile mixer strips.
class CompactTactileStripLabelBadge extends StatelessWidget {
  const CompactTactileStripLabelBadge({
    super.key,
    required this.text,
    required this.textColor,
    this.dotColor,
    this.height = 18.0,
  });

  final String text;
  final Color textColor;
  final Color? dotColor;
  final double height;

  @override
  Widget build(BuildContext context) {
    final style = _compactStripMonoStyle(textColor);
    return Container(
      height: height,
      padding: const EdgeInsets.symmetric(horizontal: 4.5),
      decoration: _compactStripClearDeco(),
      child: Center(
        widthFactor: 1.0,
        child:
            dotColor == null
                ? Text(
                  text,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: style,
                )
                : Row(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    Container(
                      width: 5.0,
                      height: 5.0,
                      decoration: BoxDecoration(
                        color: dotColor,
                        shape: BoxShape.circle,
                      ),
                    ),
                    const SizedBox(width: 4.0),
                    Flexible(
                      child: Text(
                        text,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: style,
                      ),
                    ),
                  ],
                ),
      ),
    );
  }
}
