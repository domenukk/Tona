part of 'device_rack_controls.dart';

/// Custom painter rendering a 30 Hz remote collaborator's colored ghost arc and rim dot on a rotary knob (`M8.3`).
class PeerKnobGhostArcPainter extends CustomPainter {
  const PeerKnobGhostArcPainter({
    required this.peerGhostValue,
    required this.peerGhostColor,
    this.isLightMode = false,
  });

  final double peerGhostValue;
  final Color peerGhostColor;
  final bool isLightMode;

  Color get effectiveGhostColor =>
      (isLightMode && peerGhostColor.computeLuminance() > 0.35)
          ? Color.lerp(peerGhostColor, const Color(0xFF0F172A), 0.38)!
          : peerGhostColor;

  static const double _startAngle = 0.75 * math.pi;
  static const double _sweepAngle = 1.50 * math.pi;

  @override
  void paint(Canvas canvas, Size size) {
    final ghostColor = effectiveGhostColor;
    final clamped = peerGhostValue.clamp(0.0, 1.0);
    final center = Offset(size.width / 2.0, size.height / 2.0);
    final radius = math.max(6.0, size.width / 2.0 - 2.0);
    final glowPaint =
        Paint()
          ..color = ghostColor.withValues(alpha: 0.35)
          ..style = PaintingStyle.stroke
          ..strokeWidth = 4.5
          ..strokeCap = StrokeCap.round;
    final arcPaint =
        Paint()
          ..color = ghostColor
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2.4
          ..strokeCap = StrokeCap.round;
    final rect = Rect.fromCircle(center: center, radius: radius);
    final sweep = clamped * _sweepAngle;
    canvas.drawArc(rect, _startAngle, sweep, false, glowPaint);
    canvas.drawArc(rect, _startAngle, sweep, false, arcPaint);
    final tipAngle = _startAngle + sweep;
    final tipOffset =
        center +
        Offset(math.cos(tipAngle) * radius, math.sin(tipAngle) * radius);
    canvas.drawCircle(
      tipOffset,
      2.6,
      Paint()
        ..color = ghostColor
        ..style = PaintingStyle.fill,
    );
  }

  @override
  bool shouldRepaint(covariant PeerKnobGhostArcPainter oldDelegate) =>
      (oldDelegate.peerGhostValue - peerGhostValue).abs() > 1e-4 ||
      oldDelegate.peerGhostColor != peerGhostColor ||
      oldDelegate.isLightMode != isLightMode;
}

/// Colored ghost arc and peer badge overlay rendered on a device rack knob when scrubbed by a remote peer at 30 Hz (`M8.3`).
class PeerKnobGhostArc extends StatelessWidget {
  const PeerKnobGhostArc({
    required this.peerGhostValue,
    required this.peerGhostColor,
    required this.peerGhostName,
    this.peerId,
    this.paramId,
    this.formattedValue,
    this.size = 36.0,
    this.child,
    super.key,
  });

  final double peerGhostValue;
  final Color peerGhostColor;
  final String peerGhostName;
  final String? peerId;
  final String? paramId;
  final String? formattedValue;
  final double size;
  final Widget? child;

  @override
  Widget build(BuildContext context) {
    final listenable =
        StudioThemeScope.maybeOf(context)?.themeManager ??
        Listenable.merge(const <Listenable?>[]);
    return ListenableBuilder(
      listenable: listenable,
      builder: (BuildContext context, _) {
        final badgeKeySuffix = paramId ?? 'knob';
        final badgeLabel =
            formattedValue != null && formattedValue!.isNotEmpty
                ? '$peerGhostName · $formattedValue'
                : peerGhostName;
        final isLightMode = _isRackControlsLightTheme(
          _resolveRackControlsTheme(context),
        );
        final badgeTextColor =
            isLightMode && peerGhostColor.computeLuminance() > 0.35
                ? Color.lerp(peerGhostColor, Colors.black, 0.35)!
                : peerGhostColor;
        return Stack(
          clipBehavior: Clip.none,
          alignment: Alignment.topCenter,
          children: <Widget>[
            if (child != null) child!,
            IgnorePointer(
              child: CustomPaint(
                key: Key('peer_knob_ghost_arc_$badgeKeySuffix'),
                size: Size(size, size),
                painter: PeerKnobGhostArcPainter(
                  peerGhostValue: peerGhostValue,
                  peerGhostColor: badgeTextColor,
                  isLightMode: isLightMode,
                ),
              ),
            ),
            Positioned(
              top: -18.0,
              child: IgnorePointer(
                child: Container(
                  key: Key('peer_knob_ghost_badge_$badgeKeySuffix'),
                  height: 18.0,
                  padding: const EdgeInsets.symmetric(horizontal: 5.0),
                  decoration: BoxDecoration(
                    color: Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(color: Colors.transparent, width: 0.8),
                  ),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      badgeLabel,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        fontWeight: FontWeight.w800,
                        color: badgeTextColor,
                        height: 1.1,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ],
        );
      },
    );
  }
}

typedef PeerKnobGhostOverlay = PeerKnobGhostArc;

/// Device rack rotary knob control wired to 30 Hz ephemeral peer knob scrub ghosts (`M8.3`),
/// unit-aware direct numeric text entry (preserving `device_knob_label_badge_*` and
/// `device_knob_value_badge_*` across both idle and editing states so double-tap reset works!),
/// `Alt`-drag modulation depth, mouse-wheel fine stepping, and live Info-Bar hover telemetry (`M41.2`).
class DeviceRackPeerKnobControl extends StatefulWidget {
  const DeviceRackPeerKnobControl({
    required this.trackId,
    required this.paramId,
    required this.label,
    required this.value,
    required this.onChanged,
    this.onChangeEnd,
    this.deviceIdx = 0,
    this.min = 0.0,
    this.max = 1.0,
    this.defaultValue = 0.5,
    this.unit = '',
    this.bpm,
    this.formattedValue,
    this.size = 36.0,
    this.accentColor = AppConstants.accentCyan,
    this.modDepth = 0.0,
    this.onModDepthChanged,
    this.onModDepthChangeEnd,
    this.onHoverInfoChanged,
    this.knobKey,
    this.tactileKnobKey,
    this.controller,
    this.peerGhostValue,
    this.peerGhostColor,
    this.peerGhostName,
    this.peerGhostFormattedValue,
    super.key,
  });

  final String trackId, paramId, label, unit;
  final int deviceIdx;
  final double value, min, max, defaultValue, size, modDepth;
  final double? bpm;
  final ValueChanged<double> onChanged;
  final ValueChanged<double>? onChangeEnd;
  final ValueChanged<double>? onModDepthChanged;
  final ValueChanged<double>? onModDepthChangeEnd;
  final ValueChanged<String>? onHoverInfoChanged;
  final String? formattedValue, peerGhostName, peerGhostFormattedValue;
  final Color accentColor;
  final Key? knobKey, tactileKnobKey;
  final TonaStudioController? controller;
  final double? peerGhostValue;
  final Color? peerGhostColor;

  @override
  State<DeviceRackPeerKnobControl> createState() =>
      _DeviceRackPeerKnobControlState();
}

class _DeviceRackPeerKnobControlState extends State<DeviceRackPeerKnobControl> {
  bool _isEditing = false;
  bool _hadFocus = false;
  bool _hasTypedSinceOpen = false;
  Duration? _editOpenedPointerStamp;
  late final TextEditingController _textController;
  late final FocusNode _focusNode;

  @override
  void initState() {
    super.initState();
    _textController = TextEditingController();
    _focusNode = FocusNode(onKeyEvent: _handleEditKeyEvent)
      ..addListener(_handleFocusChanged);
  }

  KeyEventResult _handleEditKeyEvent(FocusNode node, KeyEvent event) {
    if (event is KeyDownEvent &&
        event.logicalKey == LogicalKeyboardKey.escape) {
      _cancelEditing();
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  @override
  void dispose() {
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

  String _currentDisplayText() =>
      (widget.formattedValue != null && widget.formattedValue!.isNotEmpty)
          ? widget.formattedValue!
          : (widget.unit.isNotEmpty
              ? '${widget.value.toStringAsFixed(widget.value.truncateToDouble() == widget.value ? 0 : 2)} ${widget.unit}'
              : widget.value.toStringAsFixed(2));

  void _openEditing([Duration? pointerStamp]) {
    final seed = _currentDisplayText();
    _hadFocus = false;
    _hasTypedSinceOpen = false;
    _editOpenedPointerStamp = pointerStamp;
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

  void _cancelEditing() {
    if (!_isEditing) return;
    _isEditing = false;
    _hadFocus = false;
    _editOpenedPointerStamp = null;
    if (mounted) setState(() {});
  }

  void _submitText(String raw) {
    if (!_isEditing) return;
    _isEditing = false;
    _hadFocus = false;
    _editOpenedPointerStamp = null;
    try {
      final parsed = TactileRotaryKnob.parseUnitValueInput(
        raw,
        min: widget.min,
        max: widget.max,
        targetUnit: widget.unit,
        bpm: widget.bpm ?? widget.controller?.transport.bpm,
      );
      widget.onChanged(parsed);
      widget.onChangeEnd?.call(parsed);
    } on FormatException catch (e) {
      debugPrint('DeviceRackPeerKnobControl parseUnitValueInput failed: $e');
    } finally {
      if (mounted) setState(() {});
    }
  }

  void _resetToDefault() {
    if (!TactileRotaryKnob.activeDefaultDoubleClickReset) {
      return;
    }
    if (_isEditing) {
      setState(() {
        _isEditing = false;
        _hadFocus = false;
        _editOpenedPointerStamp = null;
      });
    }
    widget.onChanged(widget.defaultValue);
    widget.onChangeEnd?.call(widget.defaultValue);
  }

  @override
  Widget build(BuildContext context) {
    final scope = StudioThemeScope.maybeOf(context);
    final controller = widget.controller;
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        controller,
        controller?.themeManager,
        scope?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        final activeRemote = controller?.activePeerKnobScrubFor(
          trackId: widget.trackId,
          deviceIdx: widget.deviceIdx,
          paramId: widget.paramId,
        );
        final resolvedGhostVal =
            widget.peerGhostValue ?? activeRemote?.$2.normalizedValue;
        final resolvedGhostColor =
            widget.peerGhostColor ??
            (activeRemote != null
                ? parseTrackColorHex(activeRemote.$1.colorHex)
                : null);
        final resolvedGhostName =
            widget.peerGhostName ?? activeRemote?.$1.displayName;
        final resolvedGhostFmt =
            widget.peerGhostFormattedValue ?? activeRemote?.$2.formattedValue;
        final uLower = widget.unit.toLowerCase().replaceFirst('.', '');
        final pLower = widget.paramId.toLowerCase();
        final isLogFreq =
            (uLower == 'hz' ||
                uLower == 'khz' ||
                pLower.contains('cutoff') ||
                pLower.contains('freq')) &&
            widget.min >= 10.0 &&
            widget.max / widget.min >= 10.0;

        final studioTheme = _resolveRackControlsTheme(
          context,
          controller?.themeManager.theme,
        );
        final isLightMode = _isRackControlsLightTheme(studioTheme);
        final effectiveDisplayText = _currentDisplayText();
        final textAccentColor =
            isLightMode && widget.accentColor.computeLuminance() > 0.22
                ? Color.lerp(widget.accentColor, const Color(0xFF0F172A), 0.58)!
                : widget.accentColor;

        final Widget knob = Stack(
          alignment: Alignment.topCenter,
          children: <Widget>[
            TactileRotaryKnob(
              key:
                  widget.tactileKnobKey ??
                  Key('device_rack_knob_${widget.trackId}_${widget.paramId}'),
              gestureKey: widget.knobKey,
              label: widget.label,
              value: widget.value,
              min: widget.min,
              max: widget.max,
              defaultValue: widget.defaultValue,
              unit: widget.unit,
              bpm: widget.bpm ?? controller?.transport.bpm,
              formattedValue: widget.formattedValue,
              size: widget.size,
              accentColor: widget.accentColor,
              modDepth: widget.modDepth,
              onModDepthChanged: widget.onModDepthChanged,
              onModDepthChangeEnd: widget.onModDepthChangeEnd,
              onHoverInfoChanged:
                  widget.onHoverInfoChanged ?? controller?.setHoverInfo,
              isLogarithmic: isLogFreq,
              showLabelAndValue: false,
              onRequestExternalEdit: _openEditing,
              onChanged: (double newVal) {
                final norm = TactileRotaryKnob.valueToNormalized(
                  newVal,
                  widget.min,
                  widget.max,
                  isLogarithmic: isLogFreq,
                );
                final sentPresence =
                    controller?.scrubTrackDeviceKnobLive(
                      trackId: widget.trackId,
                      deviceIdx: widget.deviceIdx,
                      paramId: widget.paramId,
                      normalizedValue: norm,
                      formattedValue: formatDeviceParamValue(
                        newVal,
                        widget.unit,
                        widget.min,
                        widget.max,
                        paramName: widget.paramId,
                      ),
                    ) ??
                    false;
                if (sentPresence &&
                    controller != null &&
                    controller.isWsSessionConnected) {
                  final nodeKey =
                      widget.deviceIdx > 0
                          ? StudioNodeKeys.fxSlotNode(
                            widget.trackId,
                            widget.deviceIdx,
                          )
                          : widget.trackId;
                  controller.collab.sendSliderSlidie(
                    '$nodeKey.${widget.paramId}',
                    newVal,
                    widget.unit,
                  );
                }
                widget.onChanged(newVal);
              },
              onChangeEnd: (double endVal) {
                controller?.broadcastLocalPresenceFrame(
                  selectedTrackId: widget.trackId,
                  activeKnobDrag: null,
                  forceImmediate: true,
                );
                widget.onChangeEnd?.call(endVal);
              },
            ),
            Padding(
              padding: EdgeInsets.only(top: widget.size),
              child: ColoredBox(
                color: Colors.transparent,
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    const SizedBox(height: 2.0),
                    GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onDoubleTap: _resetToDefault,
                      child: Container(
                        key: Key('device_knob_label_badge_${widget.paramId}'),
                        height: 14.0,
                        padding: const EdgeInsets.symmetric(horizontal: 4.0),
                        decoration: BoxDecoration(
                          color: Colors.transparent,
                          borderRadius: BorderRadius.circular(5.0),
                          border: Border.all(
                            color: Colors.transparent,
                            width: 0.8,
                          ),
                        ),
                        child: Center(
                          widthFactor: 1.0,
                          child: Text(
                            widget.label,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontWeight: FontWeight.w600,
                              color: studioTheme.secondaryText,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(height: 2.0),
                    if (_isEditing)
                      Listener(
                        onPointerDown: (PointerDownEvent e) {
                          if (e.buttons != 0 &&
                              (e.buttons & kPrimaryMouseButton) == 0) {
                            return;
                          }
                          final openedAt = _editOpenedPointerStamp;
                          if (!_hasTypedSinceOpen &&
                              openedAt != null &&
                              e.timeStamp - openedAt <=
                                  TonaZeroLatencyTap.doubleTapTimeout) {
                            _resetToDefault();
                          }
                        },
                        child: StudioTextInputRegion(
                          child: Container(
                            key: Key(
                              'device_knob_value_badge_${widget.paramId}',
                            ),
                            width: math.max(widget.size + 14.0, 54.0),
                            height: 18.0,
                            decoration: BoxDecoration(
                              color: studioTheme.card,
                              borderRadius: BorderRadius.circular(5.0),
                              border: Border.all(
                                color: textAccentColor.withValues(alpha: 0.75),
                                width: 0.8,
                              ),
                            ),
                            alignment: Alignment.center,
                            child: Focus(
                              onKeyEvent: (FocusNode node, KeyEvent event) {
                                if (event is KeyDownEvent &&
                                    event.logicalKey ==
                                        LogicalKeyboardKey.escape) {
                                  _cancelEditing();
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
                                  fontWeight: FontWeight.w600,
                                  color: textAccentColor,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                                cursorColor: textAccentColor,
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
                      )
                    else
                      Listener(
                        onPointerDown: (PointerDownEvent e) {
                          _editOpenedPointerStamp =
                              (e.buttons == 0 ||
                                      (e.buttons & kPrimaryMouseButton) != 0)
                                  ? e.timeStamp
                                  : null;
                        },
                        child: TonaZeroLatencyTap(
                          behavior: HitTestBehavior.opaque,
                          onTap: () => _openEditing(_editOpenedPointerStamp),
                          onDoubleTap: _resetToDefault,
                          onSecondaryTapUp: (_) {
                            if (!MidiLearnManager.instance.isLearnModeActive) {
                              _openEditing();
                            }
                          },
                          child: MouseRegion(
                            cursor: SystemMouseCursors.click,
                            child: Container(
                              key: Key(
                                'device_knob_value_badge_${widget.paramId}',
                              ),
                              height: 18.0,
                              padding: EdgeInsets.symmetric(
                                horizontal: widget.size <= 26.0 ? 2.0 : 5.0,
                              ),
                              decoration: BoxDecoration(
                                color: Colors.transparent,
                                borderRadius: BorderRadius.circular(5.0),
                                border: Border.all(
                                  color: Colors.transparent,
                                  width: 0.8,
                                ),
                              ),
                              child: Center(
                                widthFactor: 1.0,
                                child: Text(
                                  effectiveDisplayText,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: TextStyle(
                                    fontFamily: AppConstants.monoFontFamily,
                                    fontSize: 10.0,
                                    height: 1.0,
                                    fontWeight: FontWeight.w600,
                                    color: textAccentColor,
                                    fontFeatures: const <FontFeature>[
                                      FontFeature.tabularFigures(),
                                    ],
                                  ),
                                ),
                              ),
                            ),
                          ),
                        ),
                      ),
                  ],
                ),
              ),
            ),
          ],
        );

        if (resolvedGhostVal != null &&
            resolvedGhostColor != null &&
            resolvedGhostName != null) {
          final rawScrubParam = activeRemote?.$2.paramId ?? widget.paramId;
          final qualifiedParamId =
              rawScrubParam.startsWith('${widget.trackId}.')
                  ? rawScrubParam
                  : '${widget.trackId}.$rawScrubParam';
          return PeerKnobGhostArc(
            key: Key(
              'device_rack_peer_ghost_${widget.trackId}_${widget.paramId}',
            ),
            peerGhostValue: resolvedGhostVal,
            peerGhostColor: resolvedGhostColor,
            peerGhostName: resolvedGhostName,
            peerId: activeRemote?.$1.peerId,
            paramId: qualifiedParamId,
            formattedValue: resolvedGhostFmt,
            size: widget.size,
            child: knob,
          );
        }
        return knob;
      },
    );
  }
}
