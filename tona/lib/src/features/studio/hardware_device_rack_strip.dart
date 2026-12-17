import 'dart:async' show unawaited;
import 'dart:math' as math;

import 'package:collection/collection.dart';
import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/material.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/protocol/studio_protocol.g.dart';
import '../../core/view_models/device_chain_view_model.dart';
import '../../core/widgets/horizontal_edge_fade_mask.dart';
import '../../core/widgets/tona_scroll_behavior.dart'
    show TonaHorizontalWheelShelf;
import '../arranger/in_place_arrangement_mixer.dart';
import '../editor/in_code_scrubber.dart';
import '../live_performance/remote_vst_viewport.dart';
import '../live_performance/tona_rack_web_iframe.dart';
import '../midi/chord_assist_dock_bar.dart';
import '../midi/keyboard_midi_input_router.dart';
import '../preferences/theme_manager.dart';
import 'device_card_visualizers.dart';
import 'device_rack_controls.dart';
import 'device_modulator_slot_bar.dart';
import 'docking_layout_engine.dart';
import 'preset_browser_dialog.dart';
import 'sidechain_picker_card.dart';
import 'timeline_ruler_and_markers.dart';
import 'track_instrument_picker_menu.dart';
import '../visualizers_and_collab/inline_element_comment_popover.dart';

import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

export 'device_card_visualizers.dart';
export 'device_rack_controls.dart';

part 'hardware_device_rack_strip_models_part.dart';
part 'hardware_device_rack_strip_cards_part.dart';
part 'hardware_device_rack_strip_knobs_part.dart';
part 'hardware_device_rack_strip_macros_part.dart';

bool _isRackLightTheme(StudioThemeData t) =>
    t.mode == StudioThemeMode.abletonLight ||
    t.background.computeLuminance() > 0.45;

/// Signature for opening the per-device preset browser from a device rack card (`M41.10`).
typedef OpenDevicePresetsCallback =
    Future<void> Function(
      BuildContext context,
      TrackId trackId,
      DeviceCardData device,
    );

/// Dynamic AST-derived DSP Device Chain Rack (`M4.3`).
///
/// Replaces the hardcoded 5-card rack with dynamic device cards derived from the
/// selected track's active device chain in `DevicesSlice` and `controller.lens`.
class HardwareDeviceRackStrip extends StatefulWidget {
  const HardwareDeviceRackStrip({
    required this.controller,
    required this.studioTheme,
    this.expandedGraphicalRack = true,
    this.compactSplitPane = false,
    this.hideRedundantTrackStrip = false,
    this.isWebPlatform = kIsWeb,
    this.devices,
    this.onDispatchIntent,
    this.onOpenDevicePresets,
    super.key,
  });

  final TonaStudioController controller;
  final StudioThemeData studioTheme;
  final bool expandedGraphicalRack,
      compactSplitPane,
      hideRedundantTrackStrip,
      isWebPlatform;
  final List<DeviceEntry>? devices;
  final void Function(StudioIntent intent)? onDispatchIntent;
  final OpenDevicePresetsCallback? onOpenDevicePresets;

  /// Opens the canonical [DevicePresetBrowserDialog] wired to [controller] for [device].
  static Future<void> openDevicePresetBrowser({
    required BuildContext context,
    required TonaStudioController controller,
    required TrackId trackId,
    required DeviceCardData device,
    String? currentDeviceArgs,
    VoidCallback? onBeforeApplyPreset,
    VoidCallback? onAfterSavePreset,
  }) async {
    final resolvedArgs =
        currentDeviceArgs ??
        extractTrackDeviceArgsFromLens(
          controller: controller,
          trackId: trackId,
          device: device,
        );
    final persistedEntries = controller.deviceChain.userDevicePresetsForType(
      device.deviceType,
    );
    final savedList = <DevicePreset>[
      for (final PersistedUserDevicePresetEntry e in persistedEntries)
        DevicePreset(
          name: e.name,
          deviceType: e.deviceType,
          args: e.args,
          category: e.category,
          description: e.description,
          isUser: true,
        ),
    ];
    await showDevicePresetDialog(
      context: context,
      deviceType: device.deviceType,
      initialPresets: savedList,
      desktopStorageDir: controller.bridge.storageDirPath,
      currentDeviceArgs: resolvedArgs,
      onSavePreset: (String name) {
        final trimmed = name.trim();
        if (trimmed.isEmpty) return;
        controller.deviceChain.saveUserDevicePreset(
          name: trimmed,
          deviceType: device.deviceType,
          args: resolvedArgs,
        );
        onAfterSavePreset?.call();
      },
      onImportPreset: (DevicePreset preset) {
        controller.deviceChain.saveUserDevicePreset(
          name: preset.name,
          deviceType: device.deviceType,
          args: preset.args,
        );
        onAfterSavePreset?.call();
      },
      onDeletePreset: (DevicePreset preset) {
        controller.deviceChain.deleteUserDevicePreset(
          name: preset.name,
          deviceType: device.deviceType,
        );
        onAfterSavePreset?.call();
      },
      onSelectPreset: (DevicePreset preset) {
        onBeforeApplyPreset?.call();
        controller.applyDevicePreset(
          trackId: trackId,
          deviceId: device.id,
          slotIndex: device.slotIndex,
          deviceType: device.deviceType,
          presetArgs: preset.args,
        );
      },
    );
  }

  @override
  State<HardwareDeviceRackStrip> createState() =>
      _HardwareDeviceRackStripState();
}

class _HardwareDeviceRackStripState extends State<HardwareDeviceRackStrip> {
  void _refreshDeviceRackState(VoidCallback fn) => setState(fn);
  final Map<String, double> _localParamValues = <String, double>{};
  final Map<String, double> _lastAstValues = <String, double>{};
  final Map<String, double> _localModulatorDepths = <String, double>{};
  final Map<int, bool> _localBypassStates = <int, bool>{};
  final Map<int, bool> _lastAstBypassStates = <int, bool>{};
  final Map<String, String?> _localSidechainSources = <String, String?>{};
  final Map<int, int?> _selectedModulatorIds = <int, int?>{};
  final Set<int> _hoveredDeviceCardIds = <int>{};
  final Map<int, List<_RenderedDeviceSlotSignature>> _lastChainSlotsByTrack =
      <int, List<_RenderedDeviceSlotSignature>>{};
  bool _macroEditorExpanded = false;
  bool _pinFxOnShuffle = true;
  int _shufflePresetCursor = 0;

  bool get _chordAssistExpanded =>
      KeyboardMidiInputRouter.instance.chordAssist.enabled;
  final Map<String, double> _localMacroValues = <String, double>{};
  final ValueNotifier<int> _visualizerRepaintNotifier = ValueNotifier<int>(0);
  double? _lastControllerCutoffHz;
  String? _primaryCutoffParamKey;
  TrackId? _lastActiveTrackId;
  int? _lastTrackCount;
  late StudioThemeData _initialManagerTheme =
      widget.controller.themeManager.theme;
  String _lastActiveModulationTargetKey = '';

  static String _computeActiveModulationTargetKey(List<ModArcTelemetry> arcs) {
    if (arcs.isEmpty) return '';
    return arcs.map((ModArcTelemetry a) => a.paramId.toLowerCase()).join('|');
  }

  void _onTelemetryModulationTargetsChanged() {
    final nextKey = _computeActiveModulationTargetKey(
      widget.controller.telemetryNotifier.value.activeModulations,
    );
    if (nextKey != _lastActiveModulationTargetKey && mounted) {
      _lastActiveModulationTargetKey = nextKey;
      setState(() {});
    }
  }

  @override
  void initState() {
    super.initState();
    _lastActiveModulationTargetKey = _computeActiveModulationTargetKey(
      widget.controller.telemetryNotifier.value.activeModulations,
    );
    widget.controller.telemetryNotifier.addListener(
      _onTelemetryModulationTargetsChanged,
    );
  }

  StudioThemeData _resolveEffectiveStudioTheme(BuildContext context) {
    final mgrTheme = widget.controller.themeManager.theme;
    final explicitTheme =
        (mgrTheme != _initialManagerTheme ||
                _isRackLightTheme(mgrTheme) ||
                (mgrTheme != StudioThemeData.nordicObsidian &&
                    widget.studioTheme == StudioThemeData.nordicObsidian))
            ? mgrTheme
            : widget.studioTheme;
    return StudioThemeScope.resolveEffective(context, explicit: explicitTheme);
  }

  StudioThemeData get _effectiveStudioTheme =>
      _resolveEffectiveStudioTheme(context);

  String _paramKey(TrackId trackId, DeviceId deviceId, ParamId paramId) =>
      '${trackId.value}_${deviceId.value}_${paramId.value}';

  String _modDepthKey(int modId, DeviceId deviceId, ParamId paramId) =>
      '$modId::${deviceId.value}::${paramId.value}';

  @override
  void didUpdateWidget(covariant HardwareDeviceRackStrip oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      oldWidget.controller.telemetryNotifier.removeListener(
        _onTelemetryModulationTargetsChanged,
      );
      _lastActiveModulationTargetKey = _computeActiveModulationTargetKey(
        widget.controller.telemetryNotifier.value.activeModulations,
      );
      widget.controller.telemetryNotifier.addListener(
        _onTelemetryModulationTargetsChanged,
      );
    }
    if (oldWidget.controller != widget.controller ||
        oldWidget.studioTheme != widget.studioTheme) {
      _initialManagerTheme = widget.controller.themeManager.theme;
    }
    if (oldWidget.controller != widget.controller ||
        oldWidget.controller.selectedInstrumentId !=
            widget.controller.selectedInstrumentId) {
      _localParamValues.clear();
      _lastAstValues.clear();
      _localModulatorDepths.clear();
      _localBypassStates.clear();
      _lastAstBypassStates.clear();
      _localSidechainSources.clear();
      _hoveredDeviceCardIds.clear();
      _lastChainSlotsByTrack.clear();
    }
  }

  @override
  void dispose() {
    widget.controller.telemetryNotifier.removeListener(
      _onTelemetryModulationTargetsChanged,
    );
    _visualizerRepaintNotifier.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final outerScope = StudioThemeScope.maybeOf(context);
    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller,
        widget.controller.store.devicesSliceNotifier,
        widget.controller.themeManager,
        outerScope?.themeManager,
        KeyboardMidiInputRouter.instance.chordAssist,
      ]),
      builder: (BuildContext context, _) {
        final strips = widget.controller.arrangementTrackStrips;
        final cutoffHz = widget.controller.activeTrackFilterCutoffHz;
        final effSel = _effectiveSelectedInstrumentId;
        final cutoffLens =
            effSel != null
                ? widget.controller.cutoffLensForTrack(effSel)
                : widget.controller.activeCutoffLens;
        final activeTrackId = _resolveActiveTrackId();
        final trackChanged =
            _lastActiveTrackId != null &&
            (_lastActiveTrackId != activeTrackId ||
                _lastTrackCount != strips.length);
        if (trackChanged) {
          _localParamValues.clear();
          _lastAstValues.clear();
          _localModulatorDepths.clear();
          _localBypassStates.clear();
          _lastAstBypassStates.clear();
          _localSidechainSources.clear();
          _hoveredDeviceCardIds.clear();
          _lastChainSlotsByTrack.clear();
        }
        _lastActiveTrackId = activeTrackId;
        _lastTrackCount = strips.length;
        final deviceCards = _resolveDeviceChain(activeTrackId);
        _reconcileDeviceChainTopology(activeTrackId, deviceCards);
        if (_localModulatorDepths.isNotEmpty) {
          final activeTargets = <String, double>{
            for (final DeviceCardData c in deviceCards)
              for (final ModulatorEntry m in c.modulators)
                if (m.targetDeviceId == c.id)
                  _modDepthKey(m.id, c.id, m.targetParamId): m.depth,
          };
          _localModulatorDepths.removeWhere((String key, double localVal) {
            final sliceDepth = activeTargets[key];
            return sliceDepth == null || (sliceDepth - localVal).abs() <= 1e-4;
          });
        }
        _primaryCutoffParamKey = _resolvePrimaryCutoffParamKey(
          activeTrackId,
          deviceCards,
        );
        if (_primaryCutoffParamKey != null &&
            !trackChanged &&
            _lastControllerCutoffHz != null &&
            (_lastControllerCutoffHz! - cutoffHz).abs() > 1e-4) {
          final isKhzUnit = deviceCards.any(
            (c) => c.params.any(
              (p) =>
                  _paramKey(activeTrackId, c.id, p.id) ==
                      _primaryCutoffParamKey &&
                  TonaUnit.parse(p.unit) == TonaUnit.khz,
            ),
          );
          _localParamValues[_primaryCutoffParamKey!] =
              isKhzUnit ? cutoffHz * TonaUnit.hzToKhzScale : cutoffHz;
        }
        _lastControllerCutoffHz = cutoffHz;
        final firstSynthIdx = deviceCards.indexWhere(
          (c) => _isSynthType(c.deviceType),
        );
        final firstFilterIdx = deviceCards.indexWhere(
          (c) => _isFilterType(c.deviceType),
        );
        final firstFxIdx = deviceCards.indexWhere(
          (c) => _isFxType(c.deviceType),
        );
        final effTheme = _effectiveStudioTheme;

        return StudioThemeScope(
          theme: effTheme,
          themeManager:
              outerScope?.themeManager ?? widget.controller.themeManager,
          child: Container(
            key: const Key('hardware_device_cards_strip'),
            height:
                (widget.expandedGraphicalRack ? 184.0 : 92.0) +
                (_macroEditorExpanded ? 28.0 : 0.0) +
                (_chordAssistExpanded ? 38.0 : 0.0),
            color: effTheme.card,
            padding: EdgeInsets.symmetric(
              horizontal: widget.compactSplitPane ? 6.0 : 8.0,
              vertical: 3.0,
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                widget.compactSplitPane
                    ? _buildCompactSplitTrackSelectorRow(
                      strips,
                      cutoffHz,
                      cutoffLens,
                    )
                    : _buildTopTrackSelectorAndCodeRow(
                      strips,
                      cutoffHz,
                      cutoffLens,
                    ),
                if (_macroEditorExpanded)
                  _buildUserMacroEditorStrip(context, effTheme),
                if (_chordAssistExpanded)
                  ChordAssistDockBar(
                    controller: widget.controller,
                    studioTheme: effTheme,
                    chordAssist: KeyboardMidiInputRouter.instance.chordAssist,
                  ),
                const SizedBox(height: 2.0),
                Expanded(
                  child:
                      deviceCards.isEmpty
                          ? _buildEmptyDeviceRack(context)
                          : ClipRect(
                            child: LayoutBuilder(
                              builder: (
                                BuildContext context,
                                BoxConstraints rackBox,
                              ) {
                                final isSplitOrCompactBox =
                                    widget.compactSplitPane ||
                                    (rackBox.maxWidth.isFinite &&
                                        rackBox.maxWidth <= 520.0);
                                final isNarrowRack =
                                    isSplitOrCompactBox ||
                                    (rackBox.maxWidth.isFinite &&
                                        rackBox.maxWidth < 460.0);
                                final isCompactHeaderRack =
                                    isNarrowRack ||
                                    deviceCards.length >= 3 ||
                                    (rackBox.maxWidth.isFinite &&
                                        rackBox.maxWidth < 920.0);
                                final showSidechainPicker =
                                    !isNarrowRack &&
                                    (!rackBox.maxWidth.isFinite ||
                                        rackBox.maxWidth >= 560.0);
                                final insertBtnW =
                                    widget.compactSplitPane ? 18.0 : 20.0;
                                final double? narrowCardW =
                                    isSplitOrCompactBox &&
                                            rackBox.maxWidth.isFinite
                                        ? (deviceCards.length == 1
                                            ? (rackBox.maxWidth -
                                                    insertBtnW * 2 -
                                                    8.0)
                                                .clamp(208.0, 360.0)
                                            : ((rackBox.maxWidth -
                                                        insertBtnW * 3) /
                                                    2.0)
                                                .floorToDouble()
                                                .clamp(186.0, 260.0))
                                        : ((isNarrowRack &&
                                                rackBox.maxWidth.isFinite)
                                            ? (rackBox.maxWidth - 20.0).clamp(
                                              204.0,
                                              464.0,
                                            )
                                            : null);
                                final visibleCards = deviceCards;
                                final needsScrollEdgeFade =
                                    isSplitOrCompactBox &&
                                    narrowCardW != null &&
                                    rackBox.maxWidth.isFinite &&
                                    (visibleCards.length * narrowCardW +
                                            (visibleCards.length + 1) *
                                                insertBtnW) >
                                        rackBox.maxWidth + 2.0;
                                final Widget
                                baseScrollRow = TonaHorizontalWheelShelf(
                                  scrollViewKey: const Key(
                                    'hardware_device_rack_horizontal_scroll',
                                  ),
                                  clipBehavior: Clip.hardEdge,
                                  padding:
                                      isSplitOrCompactBox
                                          ? const EdgeInsets.only(right: 10.0)
                                          : EdgeInsets.zero,
                                  child: Row(
                                    crossAxisAlignment:
                                        CrossAxisAlignment.stretch,
                                    children: <Widget>[
                                      _buildInsertButton(
                                        context,
                                        activeTrackId,
                                        0,
                                        compact:
                                            isNarrowRack || isCompactHeaderRack,
                                      ),
                                      for (
                                        int i = 0;
                                        i < visibleCards.length;
                                        i++
                                      ) ...<Widget>[
                                        _buildDeviceCard(
                                          visibleCards[i],
                                          i,
                                          activeTrackId,
                                          deviceCards.length,
                                          i == firstSynthIdx
                                              ? const Key(
                                                'hardware_device_card_synth',
                                              )
                                              : i == firstFilterIdx
                                              ? const Key(
                                                'hardware_device_card_filter',
                                              )
                                              : i == firstFxIdx
                                              ? const Key(
                                                'hardware_device_card_fx',
                                              )
                                              : null,
                                          deviceCards.indexWhere(
                                                (c) =>
                                                    c.name ==
                                                    visibleCards[i].name,
                                              ) ==
                                              i,
                                          isNarrowRack,
                                          narrowCardW,
                                          isCompactHeaderRack,
                                          showSidechainPicker,
                                          _isSlotZeroLockedGenerator(
                                            deviceCards,
                                            0,
                                          ),
                                          visibleCards,
                                        ),
                                        _buildInsertButton(
                                          context,
                                          activeTrackId,
                                          i + 1,
                                          compact:
                                              isNarrowRack ||
                                              isCompactHeaderRack,
                                        ),
                                      ],
                                    ],
                                  ),
                                );
                                final Widget scrollRow =
                                    needsScrollEdgeFade
                                        ? ShaderMask(
                                          blendMode: BlendMode.dstIn,
                                          shaderCallback:
                                              (Rect bounds) =>
                                                  const LinearGradient(
                                                    colors: <Color>[
                                                      Colors.white,
                                                      Colors.white,
                                                      Colors.transparent,
                                                    ],
                                                    stops: <double>[
                                                      0.0,
                                                      0.94,
                                                      1.0,
                                                    ],
                                                  ).createShader(bounds),
                                          child: baseScrollRow,
                                        )
                                        : baseScrollRow;
                                return scrollRow;
                              },
                            ),
                          ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  String? _resolvePrimaryCutoffParamKey(
    TrackId activeTrackId,
    List<DeviceCardData> cards,
  ) {
    final effSel = _effectiveSelectedInstrumentId;
    final cutoffLens =
        effSel != null
            ? widget.controller.cutoffLensForTrack(effSel)
            : widget.controller.activeCutoffLens;
    if (cutoffLens != null && cards.isNotEmpty) {
      final trackName =
          effSel ??
          widget.controller.arrangementTrackStrips.firstOrNull?.trackId;
      final chain =
          trackName != null
              ? widget.controller.lens.deviceChains.firstWhereOrNull(
                (c) => c.trackName == trackName,
              )
              : widget.controller.lens.deviceChains.firstOrNull;
      if (chain != null &&
          cutoffLens.span.startByte >= chain.baseSpan.startByte &&
          cutoffLens.span.endByte <= chain.baseSpan.endByte) {
        for (final p in cards.first.params) {
          if (p.name.toLowerCase() == 'cutoff') {
            return _paramKey(activeTrackId, cards.first.id, p.id);
          }
        }
      }
    }
    for (final c in cards.where((d) => _isFilterType(d.deviceType))) {
      for (final p in c.params) {
        if (p.name.toLowerCase() == 'cutoff') {
          return _paramKey(activeTrackId, c.id, p.id);
        }
      }
    }
    for (final c in cards) {
      for (final p in c.params) {
        if (p.name.toLowerCase() == 'cutoff') {
          return _paramKey(activeTrackId, c.id, p.id);
        }
      }
    }
    return null;
  }

  String? get _effectiveSelectedInstrumentId {
    final sel = widget.controller.selectedInstrumentId;
    if (sel != null && sel.isNotEmpty) return sel;
    if (widget.compactSplitPane) {
      return switch (widget.controller.activeTab) {
        StudioWorkbenchTab.pianoRoll =>
          widget.controller.activeMelodicSequence?.instrumentId,
        StudioWorkbenchTab.samplerChops =>
          widget.controller.activeSampleChop?.instrumentId,
        StudioWorkbenchTab.drumMatrix =>
          widget.controller.activeDrumPattern?.instrumentId,
        _ => null,
      };
    }
    return null;
  }

  TrackId _resolveActiveTrackId() {
    final sel = _effectiveSelectedInstrumentId;
    final strips = widget.controller.arrangementTrackStrips;
    final instruments = widget.controller.lens.instruments;
    final activeFile = widget.controller.activeTrackFile;
    if (activeFile.startsWith('tracks/') && activeFile.endsWith('.tona')) {
      final stem = activeFile.substring(
        'tracks/'.length,
        activeFile.length - '.tona'.length,
      );
      if (sel == null ||
          (!strips.any((s) => s.trackId == stem) &&
              !instruments.any((i) => i.instrumentId == stem))) {
        final trackFiles =
            widget.controller.workspaceTrackFiles
                .where((f) => f.startsWith('tracks/'))
                .toList();
        final fileIdx = trackFiles.indexOf(activeFile);
        if (fileIdx >= 0) return TrackId(fileIdx + 1);
      }
    }
    final parsed = int.tryParse(sel ?? '');
    if (parsed != null) return TrackId(parsed);
    final idx = strips.indexWhere((s) => s.trackId == sel);
    if (idx >= 0) return TrackId(idx + 1);
    final instIdx = instruments.indexWhere((i) => i.instrumentId == sel);
    if (instIdx >= 0) return TrackId(instIdx + 1);
    return const TrackId(1);
  }

  void _dispatch(StudioIntent intent) {
    if (widget.onDispatchIntent != null) widget.onDispatchIntent!(intent);
    widget.controller.postIntent(intent);
  }

  void _handleParamLive(
    TrackId trackId,
    DeviceId deviceId,
    ParamId paramId,
    String paramName,
    double newValue, {
    String? nodeName,
    int slotIndex = 0,
    double? dspValue,
  }) {
    _localParamValues[_paramKey(trackId, deviceId, paramId)] = newValue;
    final baseTrack =
        (nodeName != null && nodeName.isNotEmpty)
            ? nodeName
            : _resolveTrackName(trackId);
    final targetNode = DeviceChainViewModel.resolveLiveDeviceNodeTarget(
      baseTrack,
      slotIndex,
    );
    widget.controller.setLiveNodeParameter(
      targetNode,
      paramName.toLowerCase(),
      dspValue ?? newValue,
    );
    _visualizerRepaintNotifier.value++;
  }

  void _handleParamChanged(
    TrackId trackId,
    DeviceId deviceId,
    ParamId paramId,
    double newValue,
  ) {
    setState(
      () => _localParamValues[_paramKey(trackId, deviceId, paramId)] = newValue,
    );
    _dispatch(
      StudioIntentSetDeviceParam(
        trackId: trackId,
        deviceId: deviceId,
        paramId: paramId,
        value: newValue,
      ),
    );
  }

  void _handleToggleBypass(
    TrackId trackId,
    DeviceId deviceId, [
    bool currentBypassed = false,
    int slotIndex = 0,
    String? trackName,
  ]) {
    final current = _localBypassStates[deviceId.value] ?? currentBypassed;
    final nextBypassed = !current;
    setState(() => _localBypassStates[deviceId.value] = nextBypassed);
    final baseTrack =
        (trackName != null && trackName.isNotEmpty)
            ? trackName
            : _resolveTrackName(trackId);
    final targetNode = DeviceChainViewModel.resolveLiveDeviceNodeTarget(
      baseTrack,
      slotIndex,
    );
    widget.controller.setLiveNodeParameter(
      targetNode,
      StudioParamKeys.bypass,
      nextBypassed ? StudioParamBounds.maxUnit : StudioParamBounds.minUnit,
    );
    _dispatch(
      StudioIntentToggleDeviceBypass(trackId: trackId, deviceId: deviceId),
    );
  }

  void _handleInsertDevice(TrackId trackId, String deviceType, int slotIndex) {
    final prevCards = _resolveDeviceChain(trackId);
    final prevSnaps = <_DeviceSlotLocalSnapshot>[
      for (final c in prevCards) _snapshotDeviceSlotOverrides(trackId, c),
    ];
    final prevDevices =
        widget.controller.store.devicesSlice?.trackDevices
            .firstWhereOrNull((t) => t.trackId == trackId)
            ?.devices;
    _dispatch(
      StudioIntentInsertDevice(
        trackId: trackId,
        deviceType: deviceType,
        slotIndex: slotIndex,
      ),
    );
    final stabilized = stabilizeInsertedDeviceIds(
      prevDevices: prevDevices,
      afterSlice: widget.controller.store.devicesSlice,
      trackId: trackId,
      slotIndex: slotIndex,
    );
    if (stabilized != null) {
      widget.controller.store.devicesSliceNotifier.value = stabilized;
    }
    _scrubStaleControllerBypassKeys(trackId, prevCards);
    final nextCards = _resolveDeviceChain(trackId);
    final clampedInsert = slotIndex.clamp(0, prevCards.length);
    if (nextCards.length == prevCards.length + 1) {
      _clearAllOverridesForTrack(trackId, <int>{
        for (final c in prevCards) c.id.value,
        for (final c in nextCards) c.id.value,
      });
      for (int oldIdx = 0; oldIdx < prevCards.length; oldIdx++) {
        final newIdx = oldIdx < clampedInsert ? oldIdx : oldIdx + 1;
        _restoreDeviceSlotOverrides(
          trackId,
          nextCards[newIdx],
          prevSnaps[oldIdx],
        );
      }
      _recordRenderedChainSignature(trackId, nextCards);
    }
    if (mounted) setState(() {});
  }

  bool _isSlotZeroLockedGenerator(List<DeviceCardData> cards, int cardIndex) {
    if (cardIndex != 0 || cards.isEmpty) return false;
    final first = cards.first;
    return first.slotIndex == 0 &&
        (_isSynthType(first.deviceType) ||
            isSamplerDeviceType(first.deviceType) ||
            first.deviceType.toLowerCase() == 'bus');
  }

  void _handleRemoveDevice(
    TrackId trackId,
    DeviceId deviceId, {
    bool isLockedGeneratorSlot = false,
  }) {
    if (isLockedGeneratorSlot) return;
    final prevCards = _resolveDeviceChain(trackId);
    final removedIdx = prevCards.indexWhere((c) => c.id == deviceId);
    final prevSnaps = <_DeviceSlotLocalSnapshot>[
      for (final c in prevCards) _snapshotDeviceSlotOverrides(trackId, c),
    ];
    _purgeDeviceOverridesForId(trackId, deviceId.value);
    _dispatch(StudioIntentRemoveDevice(trackId: trackId, deviceId: deviceId));
    _scrubStaleControllerBypassKeys(trackId, prevCards);
    final nextCards = _resolveDeviceChain(trackId);
    if (removedIdx >= 0 && nextCards.length == prevCards.length - 1) {
      _clearAllOverridesForTrack(trackId, <int>{
        for (final c in prevCards) c.id.value,
        for (final c in nextCards) c.id.value,
      });
      for (int oldIdx = 0; oldIdx < prevCards.length; oldIdx++) {
        if (oldIdx == removedIdx) continue;
        final newIdx = oldIdx < removedIdx ? oldIdx : oldIdx - 1;
        _restoreDeviceSlotOverrides(
          trackId,
          nextCards[newIdx],
          prevSnaps[oldIdx],
        );
      }
      _recordRenderedChainSignature(trackId, nextCards);
    }
    if (mounted) setState(() {});
  }

  void _handleReorderDevice(
    TrackId trackId,
    DeviceId deviceId,
    int newSlotIndex, {
    bool isLockedGeneratorSlot = false,
    int minSlotIndex = 0,
  }) {
    if (isLockedGeneratorSlot || newSlotIndex < minSlotIndex) return;
    final prevCards = _resolveDeviceChain(trackId);
    final fromIdx = prevCards.indexWhere((c) => c.id == deviceId);
    final prevSnaps = <_DeviceSlotLocalSnapshot>[
      for (final c in prevCards) _snapshotDeviceSlotOverrides(trackId, c),
    ];
    _dispatch(
      StudioIntentReorderDevice(
        trackId: trackId,
        deviceId: deviceId,
        newSlotIndex: newSlotIndex,
      ),
    );
    _scrubStaleControllerBypassKeys(trackId, prevCards);
    final nextCards = _resolveDeviceChain(trackId);
    if (fromIdx >= 0 &&
        prevCards.isNotEmpty &&
        nextCards.length == prevCards.length) {
      final toIdx = newSlotIndex.clamp(minSlotIndex, prevCards.length - 1);
      final order = <int>[for (int i = 0; i < prevCards.length; i++) i];
      final movedOldIdx = order.removeAt(fromIdx);
      order.insert(toIdx, movedOldIdx);
      _clearAllOverridesForTrack(trackId, <int>{
        for (final c in prevCards) c.id.value,
        for (final c in nextCards) c.id.value,
      });
      for (int newIdx = 0; newIdx < nextCards.length; newIdx++) {
        _restoreDeviceSlotOverrides(
          trackId,
          nextCards[newIdx],
          prevSnaps[order[newIdx]],
        );
      }
      _recordRenderedChainSignature(trackId, nextCards);
    } else {
      _clearAllOverridesForTrack(trackId, <int>{
        for (final c in prevCards) c.id.value,
        for (final c in nextCards) c.id.value,
      });
      _recordRenderedChainSignature(trackId, nextCards);
    }
    if (mounted) setState(() {});
  }
}

Widget _rackBadge(
  Key key,
  double h,
  Widget child, {
  double? w,
  EdgeInsetsGeometry? pad,
}) => Container(
  key: key,
  width: w,
  height: h,
  padding: pad,
  decoration: BoxDecoration(
    color: Colors.transparent,
    borderRadius: BorderRadius.circular(5.0),
    border: Border.all(color: Colors.transparent, width: 0.8),
  ),
  child: Center(widthFactor: 1.0, child: child),
);
