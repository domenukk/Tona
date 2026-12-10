part of 'video_stage_panel.dart';

/// Shader browser, scene/theme/mode selectors, macro sliders, and preview painter for [VideoStagePanel].
extension _VideoStagePanelControlsExt on _VideoStagePanelState {
  bool _isLightControlTheme(StudioThemeData t) =>
      t.mode == StudioThemeMode.abletonLight ||
      t.background.computeLuminance() > 0.45;

  StudioThemeData get _effectiveStudioTheme =>
      StudioThemeScope.resolveEffective(
        context,
        explicit: widget.controller.themeManager.theme,
      );

  Color _resolveStageAccentColor(
    TonaVideoColorTheme th, {
    required bool isLightMode,
  }) => switch (th) {
    TonaVideoColorTheme.outrun => AppConstants.accentRose,
    TonaVideoColorTheme.solarGold => AppConstants.accentAmber,
    TonaVideoColorTheme.acidEmerald => AppConstants.accentTeal,
    TonaVideoColorTheme.bioluminescent => const Color(0xFF00FFCC),
    TonaVideoColorTheme.infrared => const Color(0xFFFF3366),
    TonaVideoColorTheme.monochrome =>
      isLightMode ? const Color(0xFF334155) : const Color(0xFFCCCCCC),
    _ => AppConstants.accentCyan,
  };

  Widget _buildGpuShaderBackendBadge({
    required StudioThemeData studioTheme,
    required bool isLightMode,
    required Color pillSurface,
    required Color pillBorder,
  }) {
    final status = _shaderCompileStatus;
    final hasError = status?.hasError ?? false;
    if (!hasError) return const SizedBox.shrink();
    const label = 'Shader Error';
    final errColor =
        isLightMode ? const Color(0xFFB91C1C) : AppConstants.statusError;
    return Tooltip(
      message: status?.errorMessage ?? 'Shader compile error',
      child: Container(
        key: const Key('video_stage_gpu_backend_badge'),
        height: 24.0,
        margin: const EdgeInsets.only(right: 4.0),
        padding: const EdgeInsets.symmetric(horizontal: 6.0),
        decoration: BoxDecoration(
          color: errColor.withValues(alpha: 0.14),
          borderRadius: BorderRadius.circular(5.0),
        ),
        child: Center(
          widthFactor: 1.0,
          child: Text(
            label,
            maxLines: 1,
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.0,
              height: 1.0,
              fontWeight: FontWeight.w600,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              color: errColor,
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildShaderCompileErrorBanner({
    required String errorMessage,
    required StudioThemeData studioTheme,
    required bool isLightMode,
  }) {
    final errColor =
        isLightMode ? const Color(0xFFB91C1C) : AppConstants.statusError;
    return Positioned(
      left: 6.0,
      right: 6.0,
      bottom: 6.0,
      child: Container(
        key: const Key('video_stage_shader_error_banner'),
        padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 5.0),
        decoration: BoxDecoration(
          color:
              isLightMode
                  ? const Color(0xFFFEE2E2).withValues(alpha: 0.94)
                  : const Color(0xFF281217).withValues(alpha: 0.92),
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(
            color: errColor.withValues(alpha: 0.72),
            width: 0.8,
          ),
        ),
        child: Row(
          children: <Widget>[
            TonaSvgIcon(TonaIcon.warning, size: 13.0, color: errColor),
            const SizedBox(width: 6.0),
            Expanded(
              child: Text(
                errorMessage,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.2,
                  fontWeight: FontWeight.w600,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color:
                      isLightMode
                          ? const Color(0xFF7F1D1D)
                          : studioTheme.primaryText,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildVideoControlsAndParams(TonaVideoStageState stage) {
    final studioTheme = _effectiveStudioTheme;
    return SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(10.0, 6.0, 10.0, 10.0),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Wrap(
            spacing: 12.0,
            runSpacing: 6.0,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: <Widget>[
              _buildVideoSceneSelector(stage),
              _buildVideoThemeSelector(stage),
              ..._buildVideoModeSelectorWidgets(stage),
            ],
          ),
          const SizedBox(height: 8.0),
          Container(
            key: const Key('video_stage_shader_params_card'),
            padding: const EdgeInsets.symmetric(horizontal: 4.0, vertical: 4.0),
            decoration: BoxDecoration(
              color: Colors.transparent,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: Colors.transparent, width: 0.8),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Align(
                  alignment: Alignment.centerLeft,
                  child: GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap: _resetAllVideoAndShaderParams,
                    child: Container(
                      key: const Key('video_shader_params_header_badge'),
                      height: 18.0,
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
                          'Shaders',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            height: 1.0,
                            fontWeight: FontWeight.w700,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: studioTheme.primaryText,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
                const SizedBox(height: 6.0),
                _buildShaderParamsGrid(),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildPillStripRow<T>({
    required String label,
    required Key rowKey,
    required String keyPrefix,
    required List<T> values,
    required T current,
    required String Function(T) idOf,
    required String Function(T) labelOf,
    required ValueChanged<T> onSelect,
    Color activeColor = AppConstants.accentCyan,
    VoidCallback? onResetRow,
  }) {
    final studioTheme = _effectiveStudioTheme;
    final isLightMode = _isLightControlTheme(studioTheme);
    final effectiveActiveText =
        (isLightMode && activeColor.computeLuminance() > 0.22)
            ? Color.lerp(activeColor, const Color(0xFF0F172A), 0.62)!
            : activeColor;
    return Row(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.center,
      children: <Widget>[
        ConstrainedBox(
          constraints: const BoxConstraints(minWidth: 46.0),
          child: Align(
            alignment: Alignment.centerLeft,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: onResetRow,
              child: Container(
                key: Key(
                  'video_row_label_badge_${label.replaceAll(":", "").toLowerCase()}',
                ),
                height: 19.0,
                padding: const EdgeInsets.symmetric(horizontal: 2.0),
                decoration: BoxDecoration(
                  color: Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: Colors.transparent, width: 0.8),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    label,
                    maxLines: 1,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.0,
                      fontWeight: FontWeight.w600,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                      color: studioTheme.secondaryText,
                    ),
                  ),
                ),
              ),
            ),
          ),
        ),
        const SizedBox(width: 5.0),
        PopupMenuButton<T>(
          key: rowKey,
          tooltip: label,
          padding: EdgeInsets.zero,
          color: studioTheme.card,
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(5.0),
            side: BorderSide(color: studioTheme.divider, width: 0.8),
          ),
          onSelected: (T item) {
            onSelect(item);
            _requestPausedNativeFramePoll();
          },
          itemBuilder:
              (BuildContext _) => values
                  .map(
                    (T item) => PopupMenuItem<T>(
                      key: Key('${keyPrefix}_${idOf(item)}'),
                      value: item,
                      height: 30.0,
                      child: Text(
                        labelOf(item),
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 11.0,
                          fontWeight:
                              item == current
                                  ? FontWeight.w700
                                  : FontWeight.w400,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color:
                              item == current
                                  ? effectiveActiveText
                                  : studioTheme.primaryText,
                        ),
                      ),
                    ),
                  )
                  .toList(growable: false),
          child: Container(
            height: 30.0,
            padding: const EdgeInsets.symmetric(horizontal: 10.0),
            decoration: BoxDecoration(
              color: studioTheme.interactiveSurface,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                Text(
                  labelOf(current),
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 11.0,
                    fontWeight: FontWeight.w600,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: studioTheme.primaryText,
                  ),
                ),
                const SizedBox(width: 6.0),
                TonaSvgIcon(
                  TonaIcon.chevronDown,
                  size: 10.0,
                  color: studioTheme.secondaryText,
                ),
              ],
            ),
          ),
        ),
      ],
    );
  }

  List<Widget> _buildVideoModeSelectorWidgets(TonaVideoStageState stage) {
    return <Widget>[
      _buildPillStripRow<TonaVideoSpectrumMode>(
        label: 'Spectrum',
        rowKey: const Key('video_spectrum_selector'),
        keyPrefix: 'video_spectrum',
        values: TonaVideoSpectrumMode.values,
        current: stage.spectrumMode,
        idOf: (m) => m.id,
        labelOf: (m) => m.label,
        onSelect:
            (m) => widget.controller.updateVideoOutStage(
              stage.copyWith(spectrumMode: m),
            ),
        onResetRow:
            () => widget.controller.updateVideoOutStage(
              stage.copyWith(spectrumMode: TonaVideoSpectrumMode.presetDefault),
            ),
      ),
      _buildPillStripRow<TonaVideoScopeMode>(
        label: 'Scope',
        rowKey: const Key('video_scope_selector'),
        keyPrefix: 'video_scope',
        values: TonaVideoScopeMode.values,
        current: stage.scopeMode,
        idOf: (m) => m.id,
        labelOf: (m) => m.label,
        onSelect:
            (m) => widget.controller.updateVideoOutStage(
              stage.copyWith(scopeMode: m),
            ),
        onResetRow:
            () => widget.controller.updateVideoOutStage(
              stage.copyWith(scopeMode: TonaVideoScopeMode.presetDefault),
            ),
      ),
      _buildPillStripRow<TonaVideoMirrorMode>(
        label: 'Mirror',
        rowKey: const Key('video_mirror_selector'),
        keyPrefix: 'video_mirror',
        values: TonaVideoMirrorMode.values,
        current: stage.mirrorMode,
        idOf: (m) => m.id,
        labelOf: (m) => m.label,
        onSelect:
            (m) => widget.controller.updateVideoOutStage(
              stage.copyWith(mirrorMode: m),
            ),
        onResetRow:
            () => widget.controller.updateVideoOutStage(
              stage.copyWith(mirrorMode: TonaVideoMirrorMode.none),
            ),
      ),
    ];
  }

  Widget _buildVideoSceneSelector(TonaVideoStageState stage) =>
      _buildPillStripRow<TonaVideoScenePreset>(
        label: 'Scene',
        rowKey: const Key('video_scene_selector'),
        keyPrefix: 'video_scene',
        values: TonaVideoScenePreset.values,
        current: stage.scene,
        idOf: (sc) => sc.id,
        labelOf: (sc) => sc.label,
        onSelect:
            (sc) => widget.controller.updateVideoOutStage(
              stage.copyWith(scene: sc),
            ),
        onResetRow:
            () => widget.controller.updateVideoOutStage(
              stage.copyWith(scene: TonaVideoScenePreset.cyberpunkDefault),
            ),
      );

  Widget _buildVideoThemeSelector(TonaVideoStageState stage) =>
      _buildPillStripRow<TonaVideoColorTheme>(
        label: 'Theme',
        rowKey: BottomDetailTrayKeys.videoThemeSelector,
        keyPrefix: 'video_theme',
        values: TonaVideoColorTheme.values,
        current: stage.colorTheme,
        idOf: (th) => th.id,
        labelOf: (th) => th.label,
        onSelect:
            (th) => widget.controller.updateVideoOutStage(
              stage.copyWith(colorTheme: th),
            ),
        activeColor: AppConstants.accentAmber,
        onResetRow:
            () => widget.controller.updateVideoOutStage(
              stage.copyWith(colorTheme: TonaVideoColorTheme.presetDefault),
            ),
      );

  static const List<String> _kShaderParamNames = <String>[
    'bloom',
    'kaleidoscope',
    'reactivity',
    'camera_shake',
    'zoom',
    'rotation',
    'spectrum_mode',
    'scope_mode',
    'color_theme',
    'hue_shift',
    'aberration',
    'vignette',
    'mirror_mode',
    'speed',
    'contrast',
    'strobe',
    'morph',
    'target_scene',
    'scene_mix',
    'transition_mode',
  ];

  static const List<String> _kShaderParamShortLabels = <String>[
    'Bloom',
    'Kaleido',
    'React',
    'Shake',
    'Zoom',
    'Rotate',
    'Spectrum',
    'Scope',
    'Theme',
    'Hue',
    'Chroma',
    'Vignette',
    'Mirror',
    'Speed',
    'Contrast',
    'Strobe',
    'Morph',
    'Target',
    'Mix',
    'Transit',
  ];

  /// Core performance controls (Bloom, React, Speed, Zoom, Rotate, Kaleido, Vignette, Contrast).
  static const List<int> _kPrimaryShaderParamIndices = <int>[
    0,
    2,
    13,
    4,
    5,
    1,
    11,
    14,
  ];

  /// Secondary FX & transitions (Shake, Hue, Chroma, Strobe, Morph, Target, Mix, Transit).
  static const List<int> _kSecondaryShaderParamIndices = <int>[
    3,
    9,
    10,
    15,
    16,
    17,
    18,
    19,
  ];

  static const double _kShaderSliderWheelStep = 0.02;

  static const Set<String> _kVideoOwnerIds = <String>{
    'video',
    'visuals',
    'videoout',
    'video_out',
    'shader',
    'stage',
  };

  static bool _isVideoOwnedValue(InCodeValueLens lv) {
    final owner = lv.ownerId.trim().toLowerCase();
    return _kVideoOwnerIds.contains(owner) || owner.startsWith('video');
  }

  void _commitShaderParamToScript(int index, double v) {
    final clamped = v.clamp(0.0, 1.0);
    _shaderParams[index] = clamped;
    _publishShaderParams();
    final paramName =
        index < _kShaderParamNames.length
            ? _kShaderParamNames[index]
            : 'param_$index';
    if (!kIsWeb) {
      widget.controller.setLiveNodeParameter(
        StudioNodeKeys.stage,
        paramName,
        clamped,
      );
    }
    final stage = widget.controller.videoStageState;
    if (index == VideoShaderParamIndices.bloom) {
      widget.controller.updateVideoOutStage(stage.copyWith(bloom: clamped));
      _requestPausedNativeFramePoll();
      return;
    }
    if (index == VideoShaderParamIndices.strobe) {
      widget.controller.updateVideoOutStage(stage.copyWith(strobe: clamped));
      _requestPausedNativeFramePoll();
      return;
    }
    bool scrubbedLens = false;
    for (final lv in widget.controller.lens.inCodeValues) {
      if (!_isVideoOwnedValue(lv)) continue;
      final lower = lv.paramName.toLowerCase();
      if (lower == paramName || lower == 'p$index') {
        widget.controller.scrubInCodeValue(lv, clamped);
        scrubbedLens = true;
        break;
      }
    }
    if (!scrubbedLens) {
      widget.controller.dispatchStudioEvent(<String, dynamic>{
        'event_kind': 'set_video_shader_param',
        'scene': stage.scene.tag,
        'theme': stage.colorTheme.tag,
        'bloom': stage.bloom,
        'strobe': stage.strobe,
        'param_name': paramName,
        'param_index': index,
        'value': clamped,
      });
    }
    _requestPausedNativeFramePoll();
  }

  void _applyLiveShaderParam(int index, String paramName, double v) {
    _shaderParams[index] = v;
    _publishShaderParams();
    if (!kIsWeb) {
      widget.controller.setLiveNodeParameter(
        StudioNodeKeys.stage,
        paramName,
        v,
      );
      _requestPausedNativeFramePoll();
    }
    if (index == VideoShaderParamIndices.bloom) {
      widget.controller.updateVideoOutStageLive(
        widget.controller.videoStageState.copyWith(bloom: v),
      );
    } else if (index == VideoShaderParamIndices.strobe) {
      widget.controller.updateVideoOutStageLive(
        widget.controller.videoStageState.copyWith(strobe: v),
      );
    }
  }

  Widget _buildShaderParamsGrid() {
    final studioTheme = _effectiveStudioTheme;
    final isLightMode = _isLightControlTheme(studioTheme);
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final isTouchCompact = MediaQuery.sizeOf(context).width < 1100.0;
    final tileHeight = isTouchCompact ? 38.0 : 32.0;
    const double minTileWidth = 204.0;
    const double colGap = 14.0;
    const double rowGap = 4.0;
    return ValueListenableBuilder<List<double>>(
      valueListenable: _shaderParamsNotifier,
      builder: (BuildContext context, List<double> liveParams, _) {
        return LayoutBuilder(
          builder: (BuildContext _, BoxConstraints constraints) {
            final maxW =
                constraints.maxWidth.isFinite ? constraints.maxWidth : 440.0;
            final cols = math
                .max(1, ((maxW + colGap) / (minTileWidth + colGap)).floor())
                .clamp(1, 3);
            final tileWidth = ((maxW - (cols - 1) * colGap) / cols).clamp(
              140.0,
              320.0,
            );
            Widget buildGroup(List<int> indices) => Wrap(
              spacing: colGap,
              runSpacing: rowGap,
              children: <Widget>[
                for (final int i in indices)
                  _buildTactileShaderTile(
                    index: i,
                    curVal:
                        i < liveParams.length
                            ? liveParams[i]
                            : kDefaultVideoShaderParams[i],
                    tileWidth: tileWidth,
                    tileHeight: tileHeight,
                    studioTheme: studioTheme,
                    isLightMode: isLightMode,
                    activeCyan: activeCyan,
                  ),
              ],
            );
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                buildGroup(_kPrimaryShaderParamIndices),
                const SizedBox(height: 10.0),
                Align(
                  alignment: Alignment.centerLeft,
                  child: TonaZeroLatencyTap.ink(
                    gestureKey: const Key('video_shader_fx_group_toggle'),
                    onTap: _toggleAdvancedShaderFx,
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      height: 24.0,
                      padding: const EdgeInsets.symmetric(horizontal: 4.0),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          TonaSvgIcon(
                            _showAdvancedShaderFx
                                ? TonaIcon.chevronDown
                                : TonaIcon.chevronRight,
                            size: 11.0,
                            color: studioTheme.secondaryText,
                            excludeSemantics: true,
                          ),
                          const SizedBox(width: 4.0),
                          Text(
                            'FX & Transitions',
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 10.0,
                              height: 1.0,
                              fontWeight: FontWeight.w700,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                              color: studioTheme.secondaryText,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
                if (_showAdvancedShaderFx) ...<Widget>[
                  const SizedBox(height: 4.0),
                  buildGroup(_kSecondaryShaderParamIndices),
                ],
              ],
            );
          },
        );
      },
    );
  }

  Widget _buildTactileShaderTile({
    required int index,
    required double curVal,
    required double tileWidth,
    required double tileHeight,
    required StudioThemeData studioTheme,
    required bool isLightMode,
    required Color activeCyan,
  }) {
    final label = _kShaderParamShortLabels[index];
    final paramName = _kShaderParamNames[index];
    final defaultVal = kDefaultVideoShaderParams[index];
    final isZero = curVal <= 0.005;
    final sliderAccent = isZero ? studioTheme.secondaryText : activeCyan;
    final trackBg =
        isLightMode ? const Color(0xFFE2E8F0) : const Color(0xFF0F172A);
    final tickColor =
        isLightMode
            ? const Color(0xFF64748B).withValues(alpha: 0.55)
            : Colors.white.withValues(alpha: 0.28);
    final (Key? labelKey, Key? badgeKey, Key? sliderKey) = switch (index) {
      VideoShaderParamIndices.bloom => (
        const Key('video_macro_label_badge_bloom'),
        const Key('video_macro_badge_bloom'),
        BottomDetailTrayKeys.videoBloomSlider,
      ),
      VideoShaderParamIndices.strobe => (
        const Key('video_macro_label_badge_strobe'),
        const Key('video_macro_badge_strobe'),
        BottomDetailTrayKeys.videoStrobeSlider,
      ),
      _ => (null, null, null),
    };
    final Widget labelWidget = Container(
      key: Key('shader_param_label_badge_p$index'),
      height: 22.0,
      constraints: const BoxConstraints(minWidth: 54.0, minHeight: 20.0),
      padding: const EdgeInsets.symmetric(horizontal: 2.0),
      decoration: BoxDecoration(
        color: Colors.transparent,
        borderRadius: BorderRadius.circular(5.0),
      ),
      alignment: Alignment.centerLeft,
      child: Text(
        label,
        maxLines: 1,
        softWrap: false,
        overflow: TextOverflow.clip,
        style: TextStyle(
          fontFamily: AppConstants.monoFontFamily,
          fontSize: 10.0,
          height: 1.0,
          letterSpacing: -0.2,
          fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          color: isZero ? studioTheme.secondaryText : studioTheme.primaryText,
        ),
      ),
    );
    return Tooltip(
      message:
          '$label ($paramName) · Drag, scroll wheel, or double-tap label to reset',
      child: SizedBox(
        width: tileWidth,
        height: tileHeight,
        child: Row(
          children: <Widget>[
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: () {
                _applyLiveShaderParam(index, paramName, defaultVal);
                _commitShaderParamToScript(index, defaultVal);
              },
              child:
                  labelKey != null
                      ? KeyedSubtree(
                        key: labelKey,
                        child: KeyedSubtree(key: badgeKey, child: labelWidget),
                      )
                      : labelWidget,
            ),
            const SizedBox(width: 4.0),
            Expanded(
              child: Listener(
                onPointerSignal: (PointerSignalEvent event) {
                  if (event is! PointerScrollEvent ||
                      HardwareKeyboard.instance.isShiftPressed) {
                    return;
                  }
                  final dy = event.scrollDelta.dy;
                  if (dy.abs() < 0.1 || dy.abs() < event.scrollDelta.dx.abs()) {
                    return;
                  }
                  final step =
                      dy < 0.0
                          ? _kShaderSliderWheelStep
                          : -_kShaderSliderWheelStep;
                  final rounded =
                      ((curVal + step).clamp(0.0, 1.0) * 100.0).round() / 100.0;
                  _applyLiveShaderParam(index, paramName, rounded);
                  _commitShaderParamToScript(index, rounded);
                },
                child: Builder(
                  builder: (BuildContext tileCtx) {
                    final slider = Slider(
                      key: Key('shader_param_p$index'),
                      value: curVal,
                      onChanged:
                          (double v) =>
                              _applyLiveShaderParam(index, paramName, v),
                      onChangeEnd:
                          (double v) => _commitShaderParamToScript(index, v),
                    );
                    return SliderTheme(
                      data: SliderTheme.of(tileCtx).copyWith(
                        trackHeight: 6.0,
                        trackShape: TactileCapsuleSliderTrackShape(
                          defaultValue: defaultVal,
                          tickColor: tickColor,
                        ),
                        thumbShape: TactileCapsuleSliderThumbShape(
                          coreColor:
                              isLightMode
                                  ? Colors.white
                                  : studioTheme.background,
                        ),
                        overlayShape: SliderComponentShape.noOverlay,
                        activeTrackColor: sliderAccent.withValues(
                          alpha: isZero ? 0.45 : 0.85,
                        ),
                        inactiveTrackColor: trackBg,
                        thumbColor: sliderAccent,
                      ),
                      child:
                          sliderKey != null
                              ? KeyedSubtree(key: sliderKey, child: slider)
                              : slider,
                    );
                  },
                ),
              ),
            ),
            const SizedBox(width: 4.0),
            SizedBox(
              width: 32.0,
              child: Text(
                '${(curVal * 100).round()}%',
                textAlign: TextAlign.right,
                maxLines: 1,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 10.0,
                  height: 1.0,
                  fontWeight: isZero ? FontWeight.w400 : FontWeight.w600,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                  color:
                      isZero
                          ? studioTheme.secondaryText.withValues(alpha: 0.68)
                          : studioTheme.primaryText,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

typedef _VideoStagePreviewPainter = VideoStagePreviewPainter;

/// Custom painter for visual shader stage preview with crossfade blend rendering.
class VideoStagePreviewPainter extends CustomPainter {
  const VideoStagePreviewPainter({
    required this.scene,
    required this.theme,
    required this.bloom,
    required this.strobe,
    required this.spectrumMode,
    required this.scopeMode,
    required this.mirrorMode,
    required this.currentBeat,
    required this.peakL,
    required this.peakR,
    this.activeEval,
    this.spectrumBins = const <double>[],
    this.shaderParams = const <double>[],
    this.isLightMode = false,
  });

  final TonaVideoScenePreset scene;
  final TonaVideoColorTheme theme;
  final double bloom, strobe, currentBeat, peakL, peakR;
  final TonaVideoSpectrumMode spectrumMode;
  final TonaVideoScopeMode scopeMode;
  final TonaVideoMirrorMode mirrorMode;
  final ActiveVideoSceneEvaluation? activeEval;
  final List<double> spectrumBins, shaderParams;
  final bool isLightMode;

  Color get effectiveBackgroundColor =>
      isLightMode ? const Color(0xFFF1F5F9) : const Color(0xFF080B10);

  Color get effectivePrimaryColor {
    final raw = _resolvePrimaryColor(theme);
    return isLightMode && raw.computeLuminance() > 0.35
        ? Color.lerp(raw, const Color(0xFF0F172A), 0.38)!
        : raw;
  }

  Color get effectiveSunColor =>
      isLightMode ? const Color(0xFFB45309) : AppConstants.accentAmber;

  Color get effectiveSecondaryColor =>
      isLightMode ? const Color(0xFF334155) : AppConstants.secondaryText;

  Color _resolvePrimaryColor(TonaVideoColorTheme th) => switch (th) {
    TonaVideoColorTheme.outrun => AppConstants.accentRose,
    TonaVideoColorTheme.solarGold => AppConstants.accentAmber,
    TonaVideoColorTheme.acidEmerald => AppConstants.accentTeal,
    TonaVideoColorTheme.bioluminescent => const Color(0xFF00FFCC),
    TonaVideoColorTheme.infrared => const Color(0xFFFF3366),
    TonaVideoColorTheme.monochrome =>
      isLightMode ? const Color(0xFF334155) : const Color(0xFFCCCCCC),
    _ => AppConstants.accentCyan,
  };

  void _drawOctagon(Canvas canvas, Offset ctr, double r, Paint paint) {
    final path = Path();
    for (int i = 0; i < 8; i++) {
      final a = (i * math.pi / 4.0) - (math.pi / 8.0);
      final pt = ctr + Offset(math.cos(a), math.sin(a)) * r;
      if (i == 0) {
        path.moveTo(pt.dx, pt.dy);
      } else {
        path.lineTo(pt.dx, pt.dy);
      }
    }
    path.close();
    canvas.drawPath(path, paint);
  }

  @override
  void paint(Canvas canvas, Size size) {
    final rect = Offset.zero & size;
    final primaryColor = effectivePrimaryColor;
    canvas.drawRect(rect, Paint()..color = effectiveBackgroundColor);

    final blend = activeEval?.blendWeight ?? 1.0;
    final p2 = shaderParams.length > 2 ? shaderParams[2] : 0.5;
    final p3 = shaderParams.length > 3 ? shaderParams[3] : 0.5;
    final center = Offset(size.width / 2.0, size.height / 2.0);
    final audioMod = (peakL + peakR) * 0.5;
    final radius =
        math.min(size.width, size.height) *
        (0.22 + p2 * 0.20 + audioMod * 0.05);

    // 1. Scene geometry
    if (scene == TonaVideoScenePreset.synthwaveCanyon) {
      final sunCenter = Offset(center.dx, size.height * 0.38);
      canvas.drawCircle(
        sunCenter,
        radius * 0.72,
        Paint()
          ..color = effectiveSunColor.withValues(
            alpha: (0.45 + bloom * 0.45).clamp(0.1, 1.0),
          )
          ..maskFilter = const MaskFilter.blur(BlurStyle.solid, 4.0),
      );
      final canyonPaint =
          Paint()
            ..color = primaryColor.withValues(alpha: 0.38)
            ..style = PaintingStyle.stroke
            ..strokeWidth = 1.0;
      final horizonY = size.height * 0.52;
      for (double f = 0.0; f <= 1.01; f += 0.125) {
        canvas.drawLine(
          Offset(center.dx, horizonY),
          Offset(size.width * f, size.height),
          canyonPaint,
        );
      }
      for (double h = 0.56; h < 0.98; h += 0.08) {
        canvas.drawLine(
          Offset(0.0, size.height * h),
          Offset(size.width, size.height * h),
          canyonPaint,
        );
      }
    } else if (scene == TonaVideoScenePreset.kaleidoMandala) {
      final mandalaPaint =
          Paint()
            ..color = primaryColor.withValues(
              alpha: (0.35 + bloom * 0.35).clamp(0.1, 1.0),
            )
            ..style = PaintingStyle.stroke
            ..strokeWidth = 1.4;
      for (int i = 0; i < 8; i++) {
        final angle = (i * math.pi / 4.0) + (currentBeat * 0.1);
        canvas.drawCircle(
          center + Offset(math.cos(angle), math.sin(angle)) * (radius * 0.6),
          radius * 0.38,
          mandalaPaint,
        );
      }
    } else if (scene == TonaVideoScenePreset.neonTunnel) {
      final tunnelPaint =
          Paint()
            ..color = primaryColor.withValues(
              alpha: (0.28 + bloom * 0.35).clamp(0.1, 1.0),
            )
            ..style = PaintingStyle.stroke
            ..strokeWidth = 1.5;
      for (int ring = 1; ring <= 4; ring++) {
        final ringR = radius * (0.35 + ring * 0.28);
        canvas.drawRRect(
          RRect.fromRectAndRadius(
            Rect.fromCenter(
              center: center,
              width: ringR * 1.8,
              height: ringR * 1.2,
            ),
            const Radius.circular(5.0),
          ),
          tunnelPaint,
        );
      }
    }

    // 2. Scope geometry
    if (scopeMode == TonaVideoScopeMode.octagonPortal) {
      final octPaint =
          Paint()
            ..color = primaryColor.withValues(
              alpha: (blend * (0.25 + bloom * 0.45 + audioMod * 0.3)).clamp(
                0.0,
                1.0,
              ),
            )
            ..style = PaintingStyle.stroke
            ..strokeWidth = 2.0 + bloom * 3.0 + audioMod * 2.5;
      _drawOctagon(canvas, center, radius, octPaint);
      if (mirrorMode == TonaVideoMirrorMode.quad) {
        final quadPaint =
            Paint()
              ..color = primaryColor.withValues(
                alpha: (0.20 + bloom * 0.25).clamp(0.0, 1.0),
              )
              ..style = PaintingStyle.stroke
              ..strokeWidth = 1.2;
        final cornerR = radius * 0.35;
        for (final corner in [
          Offset(size.width * 0.18, size.height * 0.22),
          Offset(size.width * 0.82, size.height * 0.22),
          Offset(size.width * 0.18, size.height * 0.78),
          Offset(size.width * 0.82, size.height * 0.78),
        ]) {
          _drawOctagon(canvas, corner, cornerR, quadPaint);
        }
      }
    } else {
      if (activeEval?.previousScene != null && blend < 0.999) {
        final prevAlpha = ((1.0 - blend) * (0.15 + bloom * 0.35)).clamp(
          0.0,
          1.0,
        );
        canvas.drawCircle(
          center,
          radius * 1.15,
          Paint()
            ..color = AppConstants.accentRose.withValues(alpha: prevAlpha)
            ..style = PaintingStyle.stroke
            ..strokeWidth = 2.0,
        );
      }
      final glowPaint =
          Paint()
            ..color = primaryColor.withValues(
              alpha: (blend *
                      (0.15 + bloom * 0.35 + p3 * 0.25 + audioMod * 0.20))
                  .clamp(0.0, 1.0),
            )
            ..style = PaintingStyle.stroke
            ..strokeWidth = 2.0 + bloom * 3.0 + p3 * 2.0 + audioMod * 2.5;
      canvas.drawCircle(center, radius, glowPaint);
    }

    // 3. Spectrum geometry
    if (spectrumMode == TonaVideoSpectrumMode.polarRing) {
      final spikePaint =
          Paint()
            ..color = primaryColor.withValues(
              alpha: (0.45 + bloom * 0.4).clamp(0.1, 1.0),
            )
            ..strokeWidth = 1.6;
      for (int i = 0; i < 24; i++) {
        final angle = i * 2.0 * math.pi / 24.0;
        final spikeLen =
            spectrumBins.isNotEmpty
                ? 6.0 +
                    normalizeVideoStageSpectrumBucket(spectrumBins, i, 24) *
                        22.0
                : 6.0 +
                    (math.sin(i * 1.5 + currentBeat * 2.0).abs() * 14.0 +
                        audioMod * 10.0);
        canvas.drawLine(
          center + Offset(math.cos(angle), math.sin(angle)) * radius,
          center +
              Offset(math.cos(angle), math.sin(angle)) * (radius + spikeLen),
          spikePaint,
        );
      }
    }

    // Bottom spectrum bars modulated by spectrumBins (or live harmonics)
    const barCount = 16;
    final barWidth = size.width / barCount;
    final barPaint =
        Paint()
          ..color = primaryColor.withValues(
            alpha: (blend * 0.55).clamp(0.1, 1.0),
          );
    for (int i = 0; i < barCount; i++) {
      final paramGain =
          (i + 2 < shaderParams.length)
              ? (0.5 + shaderParams[i + 2] * 0.5)
              : 1.0;
      final double norm;
      if (spectrumBins.isNotEmpty) {
        final bucketNorm = normalizeVideoStageSpectrumBucket(
          spectrumBins,
          i,
          barCount,
        );
        norm = bucketNorm * (0.72 + strobe * 0.28) * paramGain;
      } else if (audioMod > 0.001 || currentBeat > 0.001) {
        final harmonic =
            math.sin((i / barCount) * math.pi + currentBeat * 0.5).abs();
        norm =
            (harmonic * 0.4 + audioMod * 0.5 + strobe * 0.2).clamp(0.05, 1.0) *
            paramGain;
      } else {
        norm =
            math.sin((i / barCount) * math.pi) *
            (0.3 + strobe * 0.4) *
            paramGain;
      }
      final barHeight = (size.height * 0.4 * norm).clamp(2.0, size.height);
      canvas.drawRect(
        Rect.fromLTWH(
          i * barWidth + 1.0,
          size.height - barHeight,
          barWidth - 2.0,
          barHeight,
        ),
        barPaint,
      );
    }
  }

  @override
  bool shouldRepaint(covariant VideoStagePreviewPainter oldDelegate) =>
      oldDelegate.scene != scene ||
      oldDelegate.theme != theme ||
      oldDelegate.bloom != bloom ||
      oldDelegate.strobe != strobe ||
      oldDelegate.spectrumMode != spectrumMode ||
      oldDelegate.scopeMode != scopeMode ||
      oldDelegate.mirrorMode != mirrorMode ||
      oldDelegate.currentBeat != currentBeat ||
      oldDelegate.peakL != peakL ||
      oldDelegate.peakR != peakR ||
      oldDelegate.activeEval != activeEval ||
      oldDelegate.spectrumBins != spectrumBins ||
      oldDelegate.shaderParams != shaderParams ||
      oldDelegate.isLightMode != isLightMode;
}

/// Normalizes a bucket `[bucketIndex]` out of `[bucketCount]` from [bins],
/// supporting both linear `[0.0, 1.0]` FFT magnitudes and dB `[-90.0, 0.0]` bins.
double normalizeVideoStageSpectrumBucket(
  List<double> bins,
  int bucketIndex,
  int bucketCount,
) {
  if (bins.isEmpty || bucketCount <= 0) return 0.0;
  final isDbScale = bins.any((double b) => b < 0.0);
  final start = (bucketIndex * bins.length ~/ bucketCount).clamp(
    0,
    bins.length - 1,
  );
  final end = math.max(
    start + 1,
    ((bucketIndex + 1) * bins.length ~/ bucketCount).clamp(1, bins.length),
  );
  double bucketMax = bins[start];
  for (int j = start + 1; j < end; j++) {
    if (bins[j] > bucketMax) bucketMax = bins[j];
  }
  final rawNorm =
      isDbScale
          ? ((bucketMax + 90.0) / 90.0).clamp(0.0, 1.0)
          : bucketMax.clamp(0.0, 1.0);
  return rawNorm.clamp(0.05, 1.0);
}
