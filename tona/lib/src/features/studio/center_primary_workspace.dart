import 'dart:math' as math;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart';
import '../../core/widgets/studio_controls.dart';
import '../../core/widgets/tactile_log_fader.dart';
import '../../core/widgets/tona_scroll_behavior.dart'
    show TonaHorizontalWheelShelf;
import '../arranger/in_place_arrangement_mixer.dart';
import '../arranger/session_clip_matrix_view.dart';
import '../live_arranger/live_command_bar.dart';
import '../live_arranger/live_scene_clip_launcher_grid.dart';
import '../live_performance/xy_spring_morph_pad.dart';
import '../preferences/theme_manager.dart';
import 'center_arrangement_timeline.dart';
import 'video_stage_panel.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

part 'center_primary_workspace_mixer_part.dart';
part 'mixer_console_strips_part.dart';
part 'center_primary_workspace_master_strip_part.dart';

/// Active primary workspace view mode for the center studio stage (`M2.3`).
enum StudioViewMode {
  arrange(
    'Arrange',
    'Full-height multi-track song timeline with overview minimap',
    TonaIcon.timeline,
  ),
  live(
    'Live',
    'Full-height Scene & Clip launcher matrix with performance macros and XY morph pad',
    TonaIcon.grid,
  ),
  mix(
    'Mix',
    'Full-height mixing console with tall tactile faders, peak/RMS meters, sends, and routing',
    TonaIcon.sliders,
  ),
  video(
    'Video',
    'Full-stage audio-reactive GPU video visualizer and shader controls',
    TonaIcon.monitor,
  );

  const StudioViewMode(this.label, this.description, this.icon);

  final String label;
  final String description;
  final TonaIcon icon;
}

/// Extension syncing [StudioViewMode] on [TonaStudioController] with single source of truth.
extension StudioViewModeControllerExtension on TonaStudioController {
  /// Resolves the active [StudioViewMode] based on controller state.
  StudioViewMode get viewMode {
    if (sessionMatrixMode) return StudioViewMode.live;
    if (inPlaceMixerVisible || horizontalMixerDockMode) {
      return StudioViewMode.mix;
    }
    if (videoStageMode) return StudioViewMode.video;
    return StudioViewMode.arrange;
  }

  /// Sets the active [StudioViewMode] cleanly across SSOT state flags.
  set viewMode(StudioViewMode mode) => setViewMode(mode);

  /// Sets the active view mode and dispatches notifications.
  void setViewMode(StudioViewMode mode) {
    switch (mode) {
      case StudioViewMode.arrange:
        if (videoStageMode) setVideoStageMode(false);
        if (sessionMatrixMode) toggleArrangementSessionMode();
        if (horizontalMixerDockMode) setHorizontalMixerDockMode(false);
        if (inPlaceMixerVisible) toggleInPlaceMixer();
        break;
      case StudioViewMode.live:
        if (videoStageMode) setVideoStageMode(false);
        if (!sessionMatrixMode) toggleArrangementSessionMode();
        if (horizontalMixerDockMode) setHorizontalMixerDockMode(false);
        if (inPlaceMixerVisible) toggleInPlaceMixer();
        break;
      case StudioViewMode.mix:
        if (videoStageMode) setVideoStageMode(false);
        if (sessionMatrixMode) toggleArrangementSessionMode();
        if (!inPlaceMixerVisible && !horizontalMixerDockMode) {
          toggleInPlaceMixer();
        }
        break;
      case StudioViewMode.video:
        if (sessionMatrixMode) toggleArrangementSessionMode();
        if (horizontalMixerDockMode) setHorizontalMixerDockMode(false);
        if (inPlaceMixerVisible) toggleInPlaceMixer();
        if (!videoStageMode) setVideoStageMode(true);
        break;
    }
  }

  /// Cycles to the next core DAW view mode (`Arrange` -> `Live` -> `Mix` -> `Arrange`).
  void cycleNextViewMode() {
    switch (viewMode) {
      case StudioViewMode.arrange:
        setViewMode(StudioViewMode.live);
        break;
      case StudioViewMode.live:
        setViewMode(StudioViewMode.mix);
        break;
      case StudioViewMode.mix:
      case StudioViewMode.video:
        setViewMode(StudioViewMode.arrange);
        break;
    }
  }

  static String _formatDeviceSlotLabel(String raw) {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) {
      return trimmed;
    }
    switch (trimmed.toLowerCase()) {
      case 'lpf' || 'lowpass' || 'low_pass':
        return 'LPF';
      case 'hpf' || 'highpass' || 'high_pass':
        return 'HPF';
      case 'bpf' || 'bandpass' || 'band_pass':
        return 'BPF';
      case 'eq':
        return 'EQ';
      case 'ladderfilter' || 'ladder_filter':
        return 'Ladder';
      case 'pingpongdelay' || 'ping_pong_delay':
        return 'PingPong';
      case 'multibandcompressor' || 'multiband_compressor':
        return 'Multiband';
      case 'stereowidener' || 'stereo_widener':
        return 'Widener';
      case 'spectraldemask' || 'spectral_demask':
        return 'Demask';
      case 'convolutionreverb' || 'convolution_reverb':
        return 'Convolve';
    }
    final first = trimmed[0];
    final startsUpper =
        first == first.toUpperCase() && first != first.toLowerCase();
    if (startsUpper && trimmed != trimmed.toUpperCase()) {
      return trimmed;
    }
    if (trimmed.length == 1) {
      return trimmed.toUpperCase();
    }
    return '${first.toUpperCase()}${trimmed.substring(1).toLowerCase()}';
  }

  /// Resolves authentic device labels for [trackId] from the AST lens without fabricated fallbacks.
  List<String> devicesForTrack(String trackId) {
    final stripIdx = arrangementTrackStrips.indexWhere(
      (s) => s.trackId == trackId,
    );
    final instIdx = lens.instruments.indexWhere(
      (i) => i.instrumentId == trackId,
    );
    final resolvedTrackNum =
        stripIdx >= 0 ? stripIdx + 1 : (instIdx >= 0 ? instIdx + 1 : -1);
    final sliceEntry =
        store.devicesSlice?.trackDevices
            .where((t) => t.trackId.value == resolvedTrackNum)
            .firstOrNull;
    if (sliceEntry != null && sliceEntry.devices.isNotEmpty) {
      final seenSlice = <String>{};
      final sliceOut = <String>[];
      for (final d in sliceEntry.devices) {
        final formatted = _formatDeviceSlotLabel(d.deviceType);
        if (formatted.isNotEmpty && seenSlice.add(formatted.toLowerCase())) {
          sliceOut.add(formatted);
        }
      }
      if (sliceOut.isNotEmpty) return sliceOut;
    }
    final inst =
        lens.instruments.where((i) => i.instrumentId == trackId).firstOrNull;
    final chainDevices = lens.deviceChains
        .where((c) => c.trackName == trackId)
        .expand((c) => c.devices)
        .where(
          (d) =>
              d.methodName.toLowerCase() != 'slice' &&
              d.methodName.toLowerCase() != 'chop',
        )
        .map((d) => _formatDeviceSlotLabel(d.methodName))
        .toList(growable: false);
    final rawCandidates = <String>[
      if (inst != null && inst.moduleType.isNotEmpty)
        _formatDeviceSlotLabel(inst.moduleType),
      ...chainDevices,
      if (chainDevices.isEmpty && inst != null)
        for (final fx in inst.effects) _formatDeviceSlotLabel(fx.moduleType),
    ];
    final seen = <String>{};
    final result = <String>[];
    for (final item in rawCandidates) {
      if (item.isNotEmpty && seen.add(item.toLowerCase())) {
        result.add(item);
      }
    }
    if (result.isNotEmpty) {
      return result;
    }
    for (final v in lens.inCodeValues.where((v) => v.ownerId == trackId)) {
      final formatted = _formatDeviceSlotLabel(v.paramName);
      if (formatted.isNotEmpty && seen.add(formatted.toLowerCase())) {
        result.add(formatted);
      }
    }
    return result;
  }
}

/// Center Primary Workspace (`M2.3`) mounting the primary workspace
/// based on [StudioViewMode] (`Arrange` | `Live` | `Mix`).
class CenterPrimaryWorkspace extends StatefulWidget {
  const CenterPrimaryWorkspace({
    super.key,
    required this.controller,
    this.isTablet = false,
    this.isCompact = false,
    this.isShellEmbedded = false,
    this.enableStandaloneShortcuts = true,
    this.scrollController,
  });

  final TonaStudioController controller;
  final bool isTablet;
  final bool isCompact;
  final bool isShellEmbedded;
  final bool enableStandaloneShortcuts;
  final ScrollController? scrollController;

  @override
  State<CenterPrimaryWorkspace> createState() => _CenterPrimaryWorkspaceState();
}

class _CenterPrimaryWorkspaceState extends State<CenterPrimaryWorkspace> {
  final FocusNode _workspaceFocusNode = FocusNode(
    debugLabel: 'center_primary_workspace',
  );
  final Map<String, Offset> _sendPointerDownPos = <String, Offset>{};
  double _returnBusADb = 0.0;
  double _returnBusBDb = 0.0;
  bool _showAdvancedMixerIo = false;
  bool _showLiveCommandBar = true;

  void _toggleAdvancedMixerIo() {
    setState(() => _showAdvancedMixerIo = !_showAdvancedMixerIo);
  }

  void _toggleLiveCommandBar() {
    setState(() => _showLiveCommandBar = !_showLiveCommandBar);
  }

  void _setReturnBusLevelDb(String busKey, double db) {
    setState(() {
      if (busKey == 'a') {
        _returnBusADb = db;
      } else {
        _returnBusBDb = db;
      }
    });
  }

  @override
  void dispose() {
    _workspaceFocusNode.dispose();
    super.dispose();
  }

  KeyEventResult _handleWorkspaceKeyEvent(FocusNode node, KeyEvent event) {
    if (!widget.enableStandaloneShortcuts ||
        event is! KeyDownEvent ||
        TextFocusPolicy.isTextInputFocused() ||
        HardwareKeyboard.instance.isControlPressed ||
        HardwareKeyboard.instance.isMetaPressed ||
        HardwareKeyboard.instance.isAltPressed ||
        HardwareKeyboard.instance.isShiftPressed) {
      return KeyEventResult.ignored;
    }
    final key = event.logicalKey;
    if (key == LogicalKeyboardKey.tab) {
      widget.controller.cycleNextViewMode();
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.digit1 || key == LogicalKeyboardKey.numpad1) {
      widget.controller.setViewMode(StudioViewMode.arrange);
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.digit2 || key == LogicalKeyboardKey.numpad2) {
      widget.controller.setViewMode(StudioViewMode.live);
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.digit3 || key == LogicalKeyboardKey.numpad3) {
      widget.controller.setViewMode(StudioViewMode.mix);
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.digit4 || key == LogicalKeyboardKey.numpad4) {
      widget.controller.setViewMode(StudioViewMode.video);
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  @override
  Widget build(BuildContext context) {
    return Focus(
      focusNode: _workspaceFocusNode,
      autofocus: widget.enableStandaloneShortcuts,
      canRequestFocus: widget.enableStandaloneShortcuts,
      onKeyEvent: _handleWorkspaceKeyEvent,
      child: AnimatedBuilder(
        animation: Listenable.merge(<Listenable?>[
          widget.controller,
          widget.controller.themeManager,
          StudioThemeScope.maybeOf(context)?.themeManager,
        ]),
        builder: (BuildContext context, _) {
          final scope = StudioThemeScope.maybeOf(context);
          final studioTheme = StudioThemeScope.resolveEffective(
            context,
            fallbackPreset: widget.controller.preferences.theme.themePreset,
            explicit: widget.controller.themeManager.theme,
          );
          final mode =
              (widget.isCompact &&
                      widget.controller.viewMode != StudioViewMode.video)
                  ? StudioViewMode.arrange
                  : widget.controller.viewMode;
          return StudioThemeScope(
            theme: studioTheme,
            themeManager: scope?.themeManager ?? widget.controller.themeManager,
            child: Container(
              key: Key('center_primary_workspace_${mode.name}'),
              color: studioTheme.background,
              child: switch (mode) {
                StudioViewMode.arrange => _buildArrangeWorkspace(
                  context,
                  studioTheme,
                ),
                StudioViewMode.live => _buildLiveWorkspace(
                  context,
                  studioTheme,
                ),
                StudioViewMode.mix => _buildMixWorkspace(context, studioTheme),
                StudioViewMode.video => Container(
                  key: const Key('center_primary_video_view'),
                  color: studioTheme.background,
                  child: VideoStagePanel(controller: widget.controller),
                ),
              },
            ),
          );
        },
      ),
    );
  }

  Widget _buildArrangeWorkspace(
    BuildContext context,
    StudioThemeData studioTheme,
  ) {
    return Container(
      key: const Key('center_primary_arrange_view'),
      child: CenterArrangementTimeline(
        key: const Key('center_primary_arrange_timeline'),
        controller: widget.controller,
        studioTheme: studioTheme,
        scrollController: widget.scrollController,
        showIntegratedTrackHeaders: true,
        showInPlaceMixerColumn: false,
        enableStandaloneShortcuts:
            !widget.isShellEmbedded && widget.enableStandaloneShortcuts,
      ),
    );
  }

  Widget _buildLiveWorkspace(
    BuildContext context,
    StudioThemeData studioTheme,
  ) {
    return Column(
      key: const Key('center_primary_live_view'),
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Expanded(
          child: SessionClipMatrixView(
            controller: widget.controller,
            child: LiveSceneClipLauncherGrid(
              key: const Key('session_clip_matrix_view'),
              controller: widget.controller,
              studioTheme: studioTheme,
            ),
          ),
        ),
        _buildLiveMacroAndXyStrip(studioTheme),
        if (_showLiveCommandBar)
          LiveCommandBar(
            controller: widget.controller,
            studioTheme: studioTheme,
          ),
      ],
    );
  }

  Widget _buildLiveMacroAndXyStrip(StudioThemeData studioTheme) {
    return Container(
      key: const Key('live_macro_xy_strip'),
      height: 132.0,
      decoration: BoxDecoration(
        color: studioTheme.surface,
        border: Border(top: BorderSide(color: studioTheme.divider, width: 0.8)),
      ),
      padding: const EdgeInsets.all(8.0),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Expanded(
            flex: 7,
            child: LayoutBuilder(
              builder: (BuildContext context, BoxConstraints box) {
                final visibleKnobCount = _showLiveCommandBar ? 8.0 : 5.0;
                final knobWidth =
                    box.maxWidth.isFinite
                        ? ((box.maxWidth / visibleKnobCount) - 8.0).clamp(
                          68.0,
                          164.0,
                        )
                        : 96.0;
                final isCompactKnob = knobWidth < 88.0;
                final rawInstId = widget.controller.selectedInstrumentId;
                final selId =
                    (rawInstId != null && rawInstId.isNotEmpty)
                        ? rawInstId
                        : (widget.controller.selectedArrangementTrackId ??
                            widget
                                .controller
                                .arrangementTrackStrips
                                .firstOrNull
                                ?.trackId);
                final cutHz = (widget.controller
                            .cutoffLensForTrack(selId)
                            ?.frequencyHzValue ??
                        widget.controller.activeCutoffLens?.frequencyHzValue ??
                        (widget.controller.activeTrackFilterCutoffHz > 20.5
                            ? widget.controller.activeTrackFilterCutoffHz
                            : null) ??
                        1000.0)
                    .clamp(20.0, 20000.0);
                final trackResLens =
                    selId == null
                        ? null
                        : widget.controller.lens.inCodeValues
                            .where(
                              (InCodeValueLens v) =>
                                  v.ownerId == selId &&
                                  (v.paramName.toLowerCase() == 'resonance' ||
                                      v.paramName.toLowerCase() == 'res' ||
                                      v.paramName.toLowerCase() == 'q'),
                            )
                            .lastOrNull;
                final trackDriveLens =
                    selId == null
                        ? null
                        : widget.controller.lens.inCodeValues
                            .where(
                              (InCodeValueLens v) =>
                                  v.ownerId == selId &&
                                  v.paramName.toLowerCase() == 'drive',
                            )
                            .lastOrNull;
                final trackMixLens =
                    selId == null
                        ? null
                        : widget.controller.lens.inCodeValues
                            .where(
                              (InCodeValueLens v) =>
                                  v.ownerId == selId &&
                                  (v.paramName.toLowerCase() == 'reverb_mix' ||
                                      v.paramName.toLowerCase() == 'mix'),
                            )
                            .lastOrNull;
                final rawRes =
                    trackResLens?.numericValue ??
                    widget.controller.activeResonanceLens?.numericValue ??
                    widget.controller.activeDeviceResonance;
                final resNorm =
                    rawRes <= 1.0
                        ? rawRes.clamp(0.0, 1.0)
                        : ((rawRes - 0.1) / 9.9).clamp(0.0, 1.0);
                final driveNorm = (trackDriveLens?.numericValue ??
                        widget.controller.activeDeviceDrive)
                    .clamp(0.0, 1.0);
                final reverbNorm = (trackMixLens?.numericValue ??
                        widget.controller.activeDeviceReverbMix)
                    .clamp(0.0, 1.0);
                final selStrip =
                    widget.controller.arrangementTrackStrips
                        .where((s) => s.trackId == selId)
                        .firstOrNull ??
                    widget.controller.arrangementTrackStrips.firstOrNull;
                final pan = selStrip?.pan ?? 0.0;
                return SingleChildScrollView(
                  scrollDirection: Axis.horizontal,
                  child: Row(
                    children: <Widget>[
                      _buildMacroKnob(
                        key: const Key('live_macro_knob_1'),
                        label: 'Cutoff',
                        trackId: selId,
                        parameterId: 'cutoff',
                        defaultValue:
                            math.log(1000.0 / 20.0) / math.log(1000.0),
                        valueStr:
                            cutHz >= 1000.0
                                ? '${(cutHz / 1000.0).toStringAsFixed(1)} kHz'
                                : '${cutHz.round()} Hz',
                        normValue: (math.log(cutHz / 20.0) / math.log(1000.0))
                            .clamp(0.0, 1.0),
                        formatDragValue: (double v) {
                          final hz =
                              20.0 *
                              math.pow(1000.0, v.clamp(0.0, 1.0)).toDouble();
                          return hz >= 1000.0
                              ? '${(hz / 1000.0).toStringAsFixed(1)} kHz'
                              : '${hz.round()} Hz';
                        },
                        accent: AppConstants.accentCyan,
                        width: knobWidth,
                        onChanged: (double v) {
                          final hz =
                              20.0 *
                              math.pow(1000.0, v.clamp(0.0, 1.0)).toDouble();
                          _mixerDragPreviews.faderBaselineByTrack.putIfAbsent(
                            'macro_cutoff:$selId',
                            () => cutHz,
                          );
                          widget.controller.updateActiveTrackFilterCutoffHzLive(
                            hz,
                            trackId: selId,
                          );
                          widget.controller.recordLiveAutomationSample(
                            '$selId.cutoff',
                            hz,
                          );
                        },
                        onChangeEnd: (double v) {
                          final hz =
                              20.0 *
                              math.pow(1000.0, v.clamp(0.0, 1.0)).toDouble();
                          final baseline =
                              _mixerDragPreviews.faderBaselineByTrack.remove(
                                'macro_cutoff:$selId',
                              ) ??
                              cutHz;
                          final handled = widget.controller
                              .releaseLiveAutomationTouch(
                                '$selId.cutoff',
                                fallbackBaselineValue: baseline,
                              );
                          if (!handled) {
                            widget.controller.updateActiveTrackFilterCutoffHz(
                              hz,
                              trackId: selId,
                            );
                          }
                        },
                      ),
                      _buildMacroKnob(
                        key: const Key('live_macro_knob_2'),
                        label: isCompactKnob ? 'Reso' : 'Resonance',
                        trackId: selId,
                        parameterId: 'res',
                        defaultValue: 0.40,
                        valueStr:
                            rawRes <= 1.0
                                ? '${(rawRes.clamp(0.0, 1.0) * 100).round()}%'
                                : rawRes.toStringAsFixed(2),
                        normValue: resNorm,
                        formatDragValue:
                            (double v) =>
                                rawRes <= 1.0
                                    ? '${(v.clamp(0.0, 1.0) * 100).round()}%'
                                    : (0.1 + v.clamp(0.0, 1.0) * 9.9)
                                        .toStringAsFixed(2),
                        accent:
                            resNorm <= 0.005
                                ? studioTheme.secondaryText
                                : AppConstants.accentTeal,
                        width: knobWidth,
                        onChanged: (double v) {
                          _mixerDragPreviews.faderBaselineByTrack.putIfAbsent(
                            'macro_res:$selId',
                            () => rawRes,
                          );
                          widget.controller.updateActiveDeviceResonanceLive(
                            v,
                            trackId: selId,
                          );
                          final domRes =
                              rawRes <= 1.0
                                  ? v.clamp(0.0, 1.0)
                                  : (0.1 + v.clamp(0.0, 1.0) * 9.9);
                          widget.controller.recordLiveAutomationSample(
                            '$selId.res',
                            domRes,
                          );
                        },
                        onChangeEnd: (double v) {
                          final baseline =
                              _mixerDragPreviews.faderBaselineByTrack.remove(
                                'macro_res:$selId',
                              ) ??
                              rawRes;
                          final handled = widget.controller
                              .releaseLiveAutomationTouch(
                                '$selId.res',
                                fallbackBaselineValue: baseline,
                              );
                          if (!handled) {
                            widget.controller.updateActiveDeviceResonance(
                              v,
                              trackId: selId,
                            );
                          }
                        },
                      ),
                      _buildMacroKnob(
                        key: const Key('live_macro_knob_3'),
                        label: 'Drive',
                        trackId: selId,
                        parameterId: 'drive',
                        defaultValue: 0.25,
                        valueStr: '${(driveNorm * 100).round()}%',
                        normValue: driveNorm,
                        formatDragValue:
                            (double v) =>
                                '${(v.clamp(0.0, 1.0) * 100).round()}%',
                        accent:
                            driveNorm <= 0.005
                                ? studioTheme.secondaryText
                                : AppConstants.accentAmber,
                        width: knobWidth,
                        onChanged: (double v) {
                          _mixerDragPreviews.faderBaselineByTrack.putIfAbsent(
                            'macro_drive:$selId',
                            () => driveNorm,
                          );
                          widget.controller.updateActiveDeviceDriveLive(
                            v,
                            trackId: selId,
                          );
                          widget.controller.recordLiveAutomationSample(
                            '$selId.drive',
                            v.clamp(0.0, 1.0),
                          );
                        },
                        onChangeEnd: (double v) {
                          final baseline =
                              _mixerDragPreviews.faderBaselineByTrack.remove(
                                'macro_drive:$selId',
                              ) ??
                              driveNorm;
                          final handled = widget.controller
                              .releaseLiveAutomationTouch(
                                '$selId.drive',
                                fallbackBaselineValue: baseline,
                              );
                          if (!handled) {
                            widget.controller.updateActiveDeviceDrive(
                              v,
                              trackId: selId,
                            );
                          }
                        },
                      ),
                      _buildMacroKnob(
                        key: const Key('live_macro_knob_4'),
                        label: isCompactKnob ? 'Reverb' : 'Reverb Mix',
                        trackId: selId,
                        parameterId: 'mix',
                        defaultValue: 0.30,
                        valueStr: '${(reverbNorm * 100).round()}%',
                        normValue: reverbNorm,
                        formatDragValue:
                            (double v) =>
                                '${(v.clamp(0.0, 1.0) * 100).round()}%',
                        accent:
                            reverbNorm <= 0.005
                                ? studioTheme.secondaryText
                                : AppConstants.accentLavender,
                        width: knobWidth,
                        onChanged: (double v) {
                          _mixerDragPreviews.faderBaselineByTrack.putIfAbsent(
                            'macro_mix:$selId',
                            () => reverbNorm,
                          );
                          widget.controller.updateActiveDeviceReverbMixLive(
                            v,
                            trackId: selId,
                          );
                          widget.controller.recordLiveAutomationSample(
                            '$selId.mix',
                            v.clamp(0.0, 1.0),
                          );
                        },
                        onChangeEnd: (double v) {
                          final baseline =
                              _mixerDragPreviews.faderBaselineByTrack.remove(
                                'macro_mix:$selId',
                              ) ??
                              reverbNorm;
                          final handled = widget.controller
                              .releaseLiveAutomationTouch(
                                '$selId.mix',
                                fallbackBaselineValue: baseline,
                              );
                          if (!handled) {
                            widget.controller.updateActiveDeviceReverbMix(
                              v,
                              trackId: selId,
                            );
                          }
                        },
                      ),
                      _buildMacroKnob(
                        key: const Key('live_macro_knob_5'),
                        label: isCompactKnob ? 'Punch' : 'Intensity',
                        parameterId: 'punch_in_intensity',
                        defaultValue: 0.50,
                        valueStr:
                            '${(widget.controller.punchInIntensity * 100).round()}%',
                        normValue: widget.controller.punchInIntensity.clamp(
                          0.0,
                          1.0,
                        ),
                        formatDragValue:
                            (double v) =>
                                '${(v.clamp(0.0, 1.0) * 100).round()}%',
                        accent: AppConstants.accentCoral,
                        width: knobWidth,
                        onChanged: (double v) {
                          _mixerDragPreviews.faderBaselineByTrack.putIfAbsent(
                            'macro_punch',
                            () => widget.controller.punchInIntensity,
                          );
                          widget.controller.setPunchInIntensity(v);
                          widget.controller.recordLiveAutomationSample(
                            'master.punch_in_intensity',
                            v.clamp(0.0, 1.0),
                          );
                        },
                        onChangeEnd: (double v) {
                          final baseline =
                              _mixerDragPreviews.faderBaselineByTrack.remove(
                                'macro_punch',
                              ) ??
                              0.5;
                          widget.controller.releaseLiveAutomationTouch(
                            'master.punch_in_intensity',
                            fallbackBaselineValue: baseline,
                          );
                        },
                      ),
                      if (_showLiveCommandBar) ...<Widget>[
                        _buildMacroKnob(
                          key: const Key('live_macro_knob_6'),
                          label: isCompactKnob ? 'Master' : 'Master Vol',
                          parameterId: 'master_volume',
                          defaultValue: 48.0 / 54.0,
                          valueStr:
                              '${widget.controller.masterVolumeDb.toStringAsFixed(1)} dB',
                          normValue:
                              ((widget.controller.masterVolumeDb + 48.0) / 54.0)
                                  .clamp(0.0, 1.0),
                          formatDragValue:
                              (double v) =>
                                  '${(-48.0 + v.clamp(0.0, 1.0) * 54.0).toStringAsFixed(1)} dB',
                          accent: AppConstants.accentCyan,
                          width: knobWidth,
                          onChanged: (double v) {
                            final db = -48.0 + v.clamp(0.0, 1.0) * 54.0;
                            _mixerDragPreviews.faderBaselineByTrack.putIfAbsent(
                              'macro_master_vol',
                              () => widget.controller.masterVolumeDb,
                            );
                            widget.controller.setMasterVolumeDbLive(db);
                            widget.controller.recordLiveAutomationSample(
                              'master.gain',
                              db,
                            );
                          },
                          onChangeEnd: (double v) {
                            final db = -48.0 + v.clamp(0.0, 1.0) * 54.0;
                            final baseline =
                                _mixerDragPreviews.faderBaselineByTrack.remove(
                                  'macro_master_vol',
                                ) ??
                                widget.controller.masterVolumeDb;
                            final handled = widget.controller
                                .releaseLiveAutomationTouch(
                                  'master.gain',
                                  fallbackBaselineValue: baseline,
                                );
                            if (!handled) {
                              widget.controller.setMasterVolumeDb(db);
                            }
                          },
                        ),
                        _buildMacroKnob(
                          key: const Key('live_macro_knob_7'),
                          label: 'Tempo',
                          parameterId: 'bpm',
                          defaultValue: (120.0 - 60.0) / 140.0,
                          valueStr:
                              '${widget.controller.transport.bpm.round()} BPM',
                          normValue: ((widget.controller.transport.bpm - 60.0) /
                                  140.0)
                              .clamp(0.0, 1.0),
                          formatDragValue:
                              (double v) =>
                                  '${(60.0 + v.clamp(0.0, 1.0) * 140.0).round()} BPM',
                          accent: AppConstants.accentAmber,
                          width: knobWidth,
                          onChanged: (double v) {
                            final bpm = 60.0 + v.clamp(0.0, 1.0) * 140.0;
                            _mixerDragPreviews.faderBaselineByTrack.putIfAbsent(
                              'macro_bpm',
                              () => widget.controller.transport.bpm,
                            );
                            widget.controller.setBpmLive(bpm);
                            widget.controller.recordLiveAutomationSample(
                              'bpm',
                              bpm,
                            );
                          },
                          onChangeEnd: (double v) {
                            final bpm = 60.0 + v.clamp(0.0, 1.0) * 140.0;
                            final baseline =
                                _mixerDragPreviews.faderBaselineByTrack.remove(
                                  'macro_bpm',
                                ) ??
                                widget.controller.transport.bpm;
                            final handled = widget.controller
                                .releaseLiveAutomationTouch(
                                  'bpm',
                                  fallbackBaselineValue: baseline,
                                );
                            if (!handled) {
                              widget.controller.setBpm(bpm);
                            }
                          },
                        ),
                        _buildMacroKnob(
                          key: const Key('live_macro_knob_8'),
                          label: isCompactKnob ? 'Pan' : 'Track Pan',
                          trackId: selId,
                          parameterId: 'pan',
                          defaultValue: 0.50,
                          valueStr:
                              pan == 0.0
                                  ? 'Center'
                                  : (pan < 0.0
                                      ? 'L ${(pan.abs() * 100).round()}'
                                      : 'R ${(pan * 100).round()}'),
                          normValue: ((pan + 1.0) / 2.0).clamp(0.0, 1.0),
                          formatDragValue: (double v) {
                            final double p = -1.0 + v.clamp(0.0, 1.0) * 2.0;
                            return p.abs() < 0.005
                                ? 'Center'
                                : (p < 0.0
                                    ? 'L ${(p.abs() * 100).round()}'
                                    : 'R ${(p * 100).round()}');
                          },
                          accent: AppConstants.accentLavender,
                          width: knobWidth,
                          onChanged: (double v) {
                            if (selStrip != null) {
                              final nextPan = -1.0 + v.clamp(0.0, 1.0) * 2.0;
                              _mixerDragPreviews.faderBaselineByTrack
                                  .putIfAbsent(
                                    'macro_pan:${selStrip.trackId}',
                                    () => selStrip.pan,
                                  );
                              widget.controller.updateTrackPanLive(
                                selStrip.trackId,
                                nextPan,
                              );
                              widget.controller.notifyStudioChanged();
                              widget.controller.recordLiveAutomationSample(
                                '${selStrip.trackId}.pan',
                                nextPan,
                              );
                            }
                          },
                          onChangeEnd: (double v) {
                            if (selStrip != null) {
                              final nextPan = -1.0 + v.clamp(0.0, 1.0) * 2.0;
                              final baseline =
                                  _mixerDragPreviews.faderBaselineByTrack
                                      .remove(
                                        'macro_pan:${selStrip.trackId}',
                                      ) ??
                                  selStrip.pan;
                              final handled = widget.controller
                                  .releaseLiveAutomationTouch(
                                    '${selStrip.trackId}.pan',
                                    fallbackBaselineValue: baseline,
                                  );
                              if (!handled) {
                                widget.controller.updateTrackPan(
                                  selStrip.trackId,
                                  nextPan,
                                );
                              }
                            }
                          },
                        ),
                      ],
                    ],
                  ),
                );
              },
            ),
          ),
          Tooltip(
            message:
                _showLiveCommandBar ? 'Hide Live Console' : 'Show Live Console',
            child: Center(
              child: TonaZeroLatencyTap.ink(
                gestureKey: const Key('live_toggle_console_btn'),
                borderRadius: BorderRadius.circular(5.0),
                onTap: _toggleLiveCommandBar,
                child: Container(
                  height: 28.0,
                  padding: const EdgeInsets.symmetric(horizontal: 8.0),
                  decoration: BoxDecoration(
                    color:
                        _showLiveCommandBar
                            ? studioTheme.accentCyan.withValues(alpha: 0.16)
                            : studioTheme.interactiveSurface,
                    borderRadius: BorderRadius.circular(5.0),
                    border: Border.all(
                      color:
                          _showLiveCommandBar
                              ? studioTheme.accentCyan
                              : studioTheme.divider,
                      width: 0.8,
                    ),
                  ),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      TonaSvgIcon(
                        TonaIcon.sliders,
                        size: 12.5,
                        color:
                            _showLiveCommandBar
                                ? studioTheme.accentCyan
                                : studioTheme.secondaryText,
                      ),
                      const SizedBox(width: 4.5),
                      Text(
                        'Console',
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w700,
                          color:
                              _showLiveCommandBar
                                  ? studioTheme.accentCyan
                                  : studioTheme.secondaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
          VerticalDivider(
            width: 16.0,
            thickness: 0.8,
            color: studioTheme.divider,
          ),
          SizedBox(
            width: 140.0,
            child: XySpringMorphPad(
              key: const Key('live_xy_morph_pad'),
              controller: widget.controller,
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildMacroKnob({
    required Key key,
    required String label,
    required String valueStr,
    required double normValue,
    required Color accent,
    double width = 78.0,
    String? trackId,
    String? parameterId,
    double? defaultValue,
    String Function(double)? formatDragValue,
    required ValueChanged<double> onChanged,
    ValueChanged<double>? onChangeEnd,
  }) {
    final scopedParamId =
        parameterId == null
            ? null
            : ((trackId != null && trackId.isNotEmpty)
                ? '$trackId.$parameterId'
                : 'master.$parameterId');
    final activeRemote =
        parameterId == null
            ? null
            : widget.controller.activePeerKnobScrubFor(
              trackId: trackId,
              paramId: parameterId,
            );
    return Container(
      key: key,
      width: width,
      margin: const EdgeInsets.symmetric(horizontal: 3.0),
      padding: const EdgeInsets.symmetric(vertical: 4.0, horizontal: 2.0),
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
        border: Border.all(color: Colors.transparent, width: 0.8),
      ),
      alignment: Alignment.center,
      child: TonaRotaryKnob(
        label: label,
        paramId: scopedParamId,
        peerGhostValue: activeRemote?.$2.normalizedValue,
        peerGhostColor: activeRemote?.$1.resolvedColor,
        peerGhostName: activeRemote?.$1.displayName,
        normalizedValue: normValue,
        formattedValue: valueStr,
        formatDragValue: formatDragValue,
        accentColor: accent,
        size: 42.0,
        onResetToDefault:
            defaultValue == null
                ? null
                : () {
                  final resetNorm = defaultValue.clamp(0.0, 1.0);
                  onChanged(resetNorm);
                  onChangeEnd?.call(resetNorm);
                },
        onChanged: onChanged,
        onChangeEnd: onChangeEnd,
      ),
    );
  }

  final Set<String> _kNonAudioMixerModuleTypes = const <String>{
    'lfo',
    'envfollower',
    'env_follower',
    'envelope',
    'random',
    'sampleandhold',
    'sample_and_hold',
    'macronode',
    'macro_node',
    'videoout',
    'video_out',
  };
}
