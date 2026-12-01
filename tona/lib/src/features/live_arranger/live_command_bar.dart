import 'dart:math' as math;

import 'package:flutter/gestures.dart' show kDoubleTapTimeout;
import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart' show SchedulerBinding;

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart';
import '../preferences/theme_manager.dart';
import 'live_command_parser.dart';

/// Bottom Live Command Bar for typing and executing live console commands (`SPEC.md` §16.2).
///
/// Supports:
/// - `play #drop`, `play #chorus`, `play sub #drop`
/// - `go 33`, `go 17`, `go 17.3`, `go #chorus`, `go "Vocals in"`
/// - `loop 25..33`, `loop #break`, `loop off`
/// - `back` (return to arrangement)
/// - `record` / `record off`
/// - `now` modifier support (e.g. `play #drop now`, `go 17 now`)
class LiveCommandBar extends StatefulWidget {
  const LiveCommandBar({super.key, required this.controller, this.studioTheme});

  final TonaStudioController controller;
  final StudioThemeData? studioTheme;

  @override
  State<LiveCommandBar> createState() => _LiveCommandBarState();
}

class _LiveCommandBarState extends State<LiveCommandBar> {
  final TextEditingController _textController = TextEditingController();
  final FocusNode _focusNode = FocusNode();
  String? _lastFeedback;
  bool _lastSuccess = true;
  bool _nowModifier = false;
  bool _morphActive = false;
  final Map<String, Duration> _lastTapStampByKey = <String, Duration>{};

  void _handleZeroLatencyTap(
    String slot, {
    required VoidCallback onSingleTap,
    VoidCallback? onDoubleTap,
  }) {
    if (onDoubleTap == null) {
      onSingleTap();
      return;
    }
    final now = SchedulerBinding.instance.currentSystemFrameTimeStamp;
    final prev = _lastTapStampByKey[slot];
    if (prev != null) {
      final elapsed = now - prev;
      if (elapsed > Duration.zero && elapsed <= kDoubleTapTimeout) {
        _lastTapStampByKey.remove(slot);
        onDoubleTap();
        return;
      }
    }
    _lastTapStampByKey[slot] = now;
    SchedulerBinding.instance.ensureVisualUpdate();
    onSingleTap();
  }

  String? _resolveDynamicTrackPlayCommand(List<SectionLens> sections) {
    final videoTrackIds = <String>{
      for (final inst in widget.controller.lens.instruments)
        if (inst.moduleType.toLowerCase().contains('video') ||
            inst.instrumentId.toLowerCase() == 'stage')
          inst.instrumentId.toLowerCase(),
      'stage',
    };
    String? firstTrack;
    for (final inst in widget.controller.lens.instruments) {
      final id = inst.instrumentId.trim();
      if (id.isNotEmpty && !videoTrackIds.contains(id.toLowerCase())) {
        firstTrack = id;
        break;
      }
    }
    if (firstTrack == null) {
      for (final strip in widget.controller.arrangementTrackStrips) {
        final id = strip.trackId.trim();
        if (id.isNotEmpty && !videoTrackIds.contains(id.toLowerCase())) {
          firstTrack = id;
          break;
        }
      }
    }
    if (firstTrack == null) {
      return null;
    }
    String resolvedSection = 'drop';
    if (sections.length >= 2) {
      final secName = sections[1].name.replaceFirst('#', '').trim();
      if (secName.isNotEmpty) {
        resolvedSection = secName;
      }
    } else if (sections.isNotEmpty) {
      final secName = sections.first.name.replaceFirst('#', '').trim();
      if (secName.isNotEmpty) {
        resolvedSection = secName;
      }
    }
    return 'play $firstTrack #$resolvedSection';
  }

  @override
  void dispose() {
    _textController.dispose();
    _focusNode.dispose();
    super.dispose();
  }

  bool _isValidLiveCommand(String cmd) {
    final parts = tokenizeLiveCommand(cmd);
    if (parts.isEmpty) return false;
    final verb = parts.first.toLowerCase();
    return verb == 'play' ||
        verb == 'stop' ||
        verb == 'go' ||
        verb == 'loop' ||
        verb == 'back' ||
        verb == 'record';
  }

  void _runCommand([String? explicitCmd]) {
    final raw = (explicitCmd ?? _textController.text).trim();
    if (raw.isEmpty) return;

    final tokens = tokenizeLiveCommand(raw);
    final verb = tokens.isNotEmpty ? tokens.first.toLowerCase() : '';
    final hasNowToken = tokens.any((String t) => t.toLowerCase() == 'now');
    final supportsNow = verb == 'play' || verb == 'go';
    final cmdToRun =
        (_nowModifier && !hasNowToken && supportsNow) ? '$raw now' : raw;

    if (!_isValidLiveCommand(cmdToRun)) {
      setState(() {
        _lastFeedback = 'Unknown command: $cmdToRun';
        _lastSuccess = false;
      });
      return;
    }

    widget.controller.postIntent(
      StudioIntentExecuteLiveCommand(command: cmdToRun),
    );

    setState(() {
      _morphActive = cmdToRun.toLowerCase().contains('morph:');
      _lastFeedback = 'Executed: $cmdToRun';
      _lastSuccess = true;
      if (explicitCmd == null) {
        _textController.clear();
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final StudioThemeScope? outerScope = StudioThemeScope.maybeOf(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller,
        widget.controller.themeManager,
        outerScope?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
        final StudioThemeData? scopeMgrTheme = scope?.themeManager?.theme;
        final StudioThemeData? scopeTheme = scope?.theme;
        final StudioThemeData mgrTheme = widget.controller.themeManager.theme;
        final bool widgetThemeIsLight =
            widget.studioTheme != null &&
            (widget.studioTheme!.mode == StudioThemeMode.abletonLight ||
                widget.studioTheme!.background.computeLuminance() > 0.45);
        final StudioThemeData theme =
            widgetThemeIsLight
                ? widget.studioTheme!
                : (scope?.themeManager != null &&
                    (scope!.themeManager!.theme.mode ==
                            StudioThemeMode.abletonLight ||
                        scope.themeManager!.theme.background
                                .computeLuminance() >
                            0.45 ||
                        (scope.theme.background.computeLuminance() <= 0.45 &&
                            widget.controller.themeManager.theme.background
                                    .computeLuminance() <=
                                0.45)))
                ? scope.themeManager!.theme
                : (scopeTheme != null &&
                    (scopeTheme.mode == StudioThemeMode.abletonLight ||
                        scopeTheme.background.computeLuminance() > 0.45) &&
                    mgrTheme.background.computeLuminance() <= 0.45)
                ? scopeTheme
                : (widget.studioTheme ??
                    scopeMgrTheme ??
                    scopeTheme ??
                    mgrTheme);
        final bool isLight =
            theme.mode == StudioThemeMode.abletonLight ||
            theme.background.computeLuminance() > 0.45;
        final activeCyan =
            isLight ? const Color(0xFF0369A1) : AppConstants.accentCyan;
        final sections = widget.controller.lens.sections;
        final notifySec =
            widget.controller.telemetryNotifier.value.activeSection;
        final activeSec =
            (notifySec != null && notifySec.isNotEmpty)
                ? notifySec
                : widget.controller.telemetry.activeSection;
        final cleanActiveSec =
            activeSec?.replaceFirst('#', '').trim().toLowerCase();

        return Container(
          key: const Key('live_command_bar'),
          decoration: BoxDecoration(
            color: theme.surface,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(color: theme.divider, width: 0.8),
          ),
          padding: const EdgeInsets.symmetric(horizontal: 10.0, vertical: 6.0),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              // Top Row: Interactive Command Input & Quick Presets
              Row(
                children: <Widget>[
                  // Terminal Prompt Indicator
                  GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap: () {
                      setState(() {
                        _textController.clear();
                        _lastFeedback = null;
                        _nowModifier = false;
                        _morphActive = false;
                      });
                    },
                    child: Container(
                      key: const Key('live_command_prompt_badge'),
                      height: 28.0,
                      padding: const EdgeInsets.symmetric(horizontal: 8.0),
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
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            TonaSvgIcon(
                              TonaIcon.grid,
                              size: 12.0,
                              color: activeCyan,
                            ),
                            const SizedBox(width: 4.0),
                            Text(
                              'Live >',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight: FontWeight.w800,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: activeCyan,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),

                  const SizedBox(width: 8.0),

                  // Command Text Input Field
                  Expanded(
                    child: SizedBox(
                      height: 28.0,
                      child: StudioTextInputRegion(
                        child: TextField(
                          key: const Key('live_command_input'),
                          controller: _textController,
                          focusNode: _focusNode,
                          selectionControls: EmptyTextSelectionControls(),
                          onChanged: (_) => setState(() {}),
                          onSubmitted: (String val) => _runCommand(val),
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 11.0,
                            height: 1.0,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: theme.primaryText,
                          ),
                          decoration: InputDecoration(
                            hintText:
                                'Enter live command (e.g. play #drop, loop 1..9)...',
                            hintStyle: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color: theme.mutedText,
                            ),
                            filled: true,
                            fillColor: theme.card,
                            contentPadding: const EdgeInsets.symmetric(
                              horizontal: 10.0,
                              vertical: 0.0,
                            ),
                            border: OutlineInputBorder(
                              borderRadius: BorderRadius.circular(5.0),
                              borderSide: BorderSide(
                                color: theme.divider,
                                width: 0.8,
                              ),
                            ),
                            enabledBorder: OutlineInputBorder(
                              borderRadius: BorderRadius.circular(5.0),
                              borderSide: BorderSide(
                                color: theme.divider,
                                width: 0.8,
                              ),
                            ),
                            focusedBorder: OutlineInputBorder(
                              borderRadius: BorderRadius.circular(5.0),
                              borderSide: BorderSide(
                                color: activeCyan,
                                width: 0.8,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),

                  if (_lastFeedback != null) ...<Widget>[
                    const SizedBox(width: 8.0),
                    GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onTap:
                          () => _handleZeroLatencyTap(
                            'feedback_badge',
                            onSingleTap:
                                () => setState(() => _lastFeedback = null),
                            onDoubleTap: () {
                              _textController.clear();
                              setState(() {
                                _lastFeedback = null;
                                _nowModifier = false;
                                _morphActive = false;
                              });
                            },
                          ),
                      child: Container(
                        key: const Key('live_command_feedback_badge'),
                        height: 28.0,
                        padding: const EdgeInsets.symmetric(horizontal: 8.0),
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
                            _lastFeedback!,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontWeight: FontWeight.w600,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color:
                                  _lastSuccess
                                      ? (isLight
                                          ? const Color(0xFF047857)
                                          : AppConstants.statusGreen)
                                      : (isLight
                                          ? const Color(0xFFB91C1C)
                                          : AppConstants.accentCoral),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ],

                  const SizedBox(width: 6.0),

                  // NOW Modifier Toggle Button
                  InkWell(
                    key: const Key('live_command_now_toggle'),
                    onTap:
                        () => _handleZeroLatencyTap(
                          'now_toggle',
                          onSingleTap: () {
                            setState(() => _nowModifier = !_nowModifier);
                          },
                          onDoubleTap: () {
                            setState(() => _nowModifier = false);
                          },
                        ),
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      key: const Key('live_command_now_badge'),
                      height: 28.0,
                      padding: const EdgeInsets.symmetric(horizontal: 8.0),
                      decoration: BoxDecoration(
                        color:
                            _nowModifier
                                ? (isLight
                                        ? const Color(0xFFB91C1C)
                                        : AppConstants.accentCoral)
                                    .withValues(alpha: isLight ? 0.16 : 0.25)
                                : theme.interactiveSurface,
                        borderRadius: BorderRadius.circular(5.0),
                        border: Border.all(
                          color:
                              _nowModifier
                                  ? (isLight
                                      ? const Color(0xFFB91C1C)
                                      : AppConstants.accentCoral)
                                  : theme.divider,
                          width: 0.8,
                        ),
                      ),
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          'Now',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w800,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color:
                                _nowModifier
                                    ? (isLight
                                        ? const Color(0xFFB91C1C)
                                        : AppConstants.accentCoral)
                                    : theme.secondaryText,
                          ),
                        ),
                      ),
                    ),
                  ),

                  const SizedBox(width: 6.0),

                  // Execute / Run Button
                  Builder(
                    builder: (BuildContext context) {
                      final hasCommandText =
                          _textController.text.trim().isNotEmpty;
                      final runBg =
                          hasCommandText
                              ? activeCyan
                              : theme.interactiveSurface;
                      final runBorder =
                          hasCommandText ? activeCyan : theme.divider;
                      final runFg =
                          hasCommandText
                              ? (isLight ? Colors.white : Colors.black)
                              : theme.secondaryText;
                      return InkWell(
                        key: const Key('live_command_execute_btn'),
                        onTap: () => _runCommand(),
                        borderRadius: BorderRadius.circular(5.0),
                        child: Container(
                          key: const Key('live_command_execute_badge'),
                          height: 28.0,
                          padding: const EdgeInsets.symmetric(horizontal: 12.0),
                          decoration: BoxDecoration(
                            color: runBg,
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(color: runBorder, width: 0.8),
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              'Run',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.0,
                                height: 1.0,
                                fontWeight:
                                    hasCommandText
                                        ? FontWeight.w800
                                        : FontWeight.w600,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: runFg,
                              ),
                            ),
                          ),
                        ),
                      );
                    },
                  ),
                ],
              ),

              const SizedBox(height: 6.0),

              // Bottom Row: Quick Command Chips + Scene Trigger compatibility buttons
              SingleChildScrollView(
                scrollDirection: Axis.horizontal,
                child: Builder(
                  builder: (BuildContext context) {
                    final rawTs =
                        widget.controller.transport.timeSignature.trim();
                    final slash = rawTs.indexOf('/');
                    final numVal =
                        slash > 0
                            ? (int.tryParse(rawTs.substring(0, slash).trim()) ??
                                4)
                            : 4;
                    final denVal =
                        slash > 0
                            ? (int.tryParse(
                                  rawTs.substring(slash + 1).trim(),
                                ) ??
                                4)
                            : 4;
                    final bpb =
                        (numVal > 0 && denVal > 0)
                            ? numVal * (4.0 / denVal)
                            : 4.0;
                    final targetSec =
                        sections.length >= 2
                            ? sections[1]
                            : (sections.isNotEmpty ? sections.first : null);
                    final goBar =
                        targetSec != null
                            ? math.max(
                              1,
                              (targetSec.startBeat / bpb).round() + 1,
                            )
                            : 5;
                    final loopEndBar =
                        targetSec != null
                            ? math.max(
                              goBar + 1,
                              ((targetSec.startBeat +
                                              math.max(
                                                bpb,
                                                targetSec.durationBeats,
                                              )) /
                                          bpb)
                                      .round() +
                                  1,
                            )
                            : goBar + 4;
                    final goCmd = 'go $goBar';
                    final loopCmd = 'loop $goBar..$loopEndBar';
                    final firstTargetSecName =
                        targetSec != null
                            ? targetSec.name.replaceFirst('#', '').trim()
                            : 'drop';
                    final playSecCmd =
                        'play #${firstTargetSecName.isEmpty ? "drop" : firstTargetSecName}';
                    return Row(
                      children: <Widget>[
                        _buildQuickChip(
                          playSecCmd,
                          () => _runCommand(playSecCmd),
                          theme,
                        ),
                        Builder(
                          builder: (BuildContext context) {
                            final trackPlayCmd =
                                _resolveDynamicTrackPlayCommand(sections);
                            if (trackPlayCmd == null) {
                              return const SizedBox.shrink();
                            }
                            return _buildQuickChip(
                              trackPlayCmd,
                              () => _runCommand(trackPlayCmd),
                              theme,
                            );
                          },
                        ),
                        _buildQuickChip(goCmd, () => _runCommand(goCmd), theme),
                        _buildQuickChip(
                          loopCmd,
                          () => _runCommand(loopCmd),
                          theme,
                        ),
                        _buildQuickChip(
                          'back',
                          () => _runCommand('back'),
                          theme,
                        ),
                        _buildQuickChip(
                          'record',
                          () => _runCommand('record'),
                          theme,
                        ),

                        const SizedBox(width: 8.0),
                        VerticalDivider(
                          width: 12.0,
                          thickness: 0.8,
                          color: theme.divider,
                        ),

                        // Compatibility scene triggers: `live_scene_trigger_btn_$i`
                        for (int i = 0; i < sections.length; i++)
                          Builder(
                            builder: (BuildContext context) {
                              final cleanSecName =
                                  sections[i].name.replaceFirst('#', '').trim();
                              final isSecActive =
                                  cleanActiveSec != null &&
                                  cleanActiveSec.isNotEmpty &&
                                  cleanSecName.toLowerCase() == cleanActiveSec;
                              return Padding(
                                padding: const EdgeInsets.only(right: 4.0),
                                child: InkWell(
                                  key: Key('live_scene_trigger_btn_$i'),
                                  onTap:
                                      () => _handleZeroLatencyTap(
                                        'scene_trigger_$i',
                                        onSingleTap: () {
                                          widget.controller.jumpToSection(
                                            sections[i].name,
                                          );
                                          _runCommand('play #$cleanSecName');
                                        },
                                        onDoubleTap:
                                            () =>
                                                widget.controller.setLoopRegion(
                                                  sections[i].startBeat,
                                                  sections[i].durationBeats,
                                                ),
                                      ),
                                  borderRadius: BorderRadius.circular(5.0),
                                  child: Container(
                                    key: Key('live_scene_trigger_badge_$i'),
                                    height: 24.0,
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 8.0,
                                    ),
                                    decoration: BoxDecoration(
                                      color:
                                          isSecActive
                                              ? activeCyan.withValues(
                                                alpha: isLight ? 0.16 : 0.16,
                                              )
                                              : theme.interactiveSurface,
                                      borderRadius: BorderRadius.circular(5.0),
                                      border: Border.all(
                                        color:
                                            isSecActive
                                                ? activeCyan
                                                : theme.divider,
                                        width: 0.8,
                                      ),
                                    ),
                                    child: Center(
                                      widthFactor: 1.0,
                                      child: Text(
                                        '#$cleanSecName',
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.0,
                                          height: 1.0,
                                          fontWeight:
                                              isSecActive
                                                  ? FontWeight.w700
                                                  : FontWeight.w600,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                          color:
                                              isSecActive
                                                  ? activeCyan
                                                  : theme.primaryText,
                                        ),
                                      ),
                                    ),
                                  ),
                                ),
                              );
                            },
                          ),

                        // Compatibility Morph button: `live_morph_button`
                        Builder(
                          builder: (BuildContext context) {
                            final isMorphActive =
                                _morphActive ||
                                widget.controller.xyMorphPadHeld ||
                                widget.controller.xyMorphRecordArmed;
                            final activeLavender =
                                isLight
                                    ? const Color(0xFF6D28D9)
                                    : AppConstants.accentLavender;
                            return InkWell(
                              key: const Key('live_morph_button'),
                              onTap:
                                  () => _handleZeroLatencyTap(
                                    'live_morph_button',
                                    onSingleTap: () {
                                      setState(() => _morphActive = true);
                                      final target =
                                          sections.isNotEmpty
                                              ? sections.first.name
                                              : 'intro';
                                      widget.controller.morphToSection(target);
                                    },
                                    onDoubleTap: () => _runCommand('back'),
                                  ),
                              borderRadius: BorderRadius.circular(5.0),
                              child: Container(
                                key: const Key('live_morph_badge'),
                                height: 24.0,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 8.0,
                                ),
                                decoration: BoxDecoration(
                                  color:
                                      isMorphActive
                                          ? activeLavender.withValues(
                                            alpha: isLight ? 0.16 : 0.20,
                                          )
                                          : theme.interactiveSurface,
                                  borderRadius: BorderRadius.circular(5.0),
                                  border: Border.all(
                                    color:
                                        isMorphActive
                                            ? activeLavender
                                            : theme.divider,
                                    width: 0.8,
                                  ),
                                ),
                                child: Center(
                                  widthFactor: 1.0,
                                  child: Text(
                                    'Morph 4b',
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 10.0,
                                      height: 1.0,
                                      fontWeight: FontWeight.w700,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                      color:
                                          isMorphActive
                                              ? activeLavender
                                              : theme.secondaryText,
                                    ),
                                  ),
                                ),
                              ),
                            );
                          },
                        ),
                      ],
                    );
                  },
                ),
              ),
            ],
          ),
        );
      },
    );
  }

  Widget _buildQuickChip(
    String label,
    VoidCallback onTap,
    StudioThemeData theme,
  ) {
    return Padding(
      padding: const EdgeInsets.only(right: 5.0),
      child: InkWell(
        key: Key('live_quick_chip_$label'),
        onTap:
            () => _handleZeroLatencyTap(
              'quick_chip_$label',
              onSingleTap: onTap,
              onDoubleTap: () => setState(() => _textController.text = label),
            ),
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          key: Key('live_quick_chip_badge_$label'),
          height: 24.0,
          padding: const EdgeInsets.symmetric(horizontal: 8.0),
          decoration: BoxDecoration(
            color: theme.interactiveSurface,
            borderRadius: BorderRadius.circular(5.0),
            border: Border.all(color: theme.divider, width: 0.8),
          ),
          child: Center(
            widthFactor: 1.0,
            child: Text(
              label,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                height: 1.0,
                fontWeight: FontWeight.w600,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                color: theme.secondaryText,
              ),
            ),
          ),
        ),
      ),
    );
  }
}
