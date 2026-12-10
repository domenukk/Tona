part of 'preferences_modal.dart';

extension _PreferencesModalDisplayPart on _PreferencesModalState {
  Widget _buildDisplayTab() {
    final display = _prefs.display;
    return ListView(
      padding: const EdgeInsets.only(bottom: 12),
      children: <Widget>[
        _buildSectionTitle('Interface Scaling & Ergonomics'),
        const SizedBox(height: 8),
        _buildDropdownRow(
          label: 'UI Scale Factor',
          value:
              display.uiScale == 1.0
                  ? '100% (Default)'
                  : '${(display.uiScale * 100).toInt()}%',
          defaultValue: '100% (Default)',
          items: const <String>[
            '75%',
            '100% (Default)',
            '125%',
            '150%',
            '200%',
          ],
          onChanged: (String? val) {
            if (val != null) {
              final raw = val.replaceAll(' (Default)', '').replaceAll('%', '');
              final scale = (double.tryParse(raw) ?? 100.0) / 100.0;
              updateState(() {
                _prefs = _prefs.copyWith(
                  display: display.copyWith(uiScale: scale),
                );
              });
            }
          },
        ),
        const SizedBox(height: 10),
        _buildDropdownRow(
          label: 'Knob Drag Dynamics',
          value: display.knobDragMode.displayName,
          defaultValue: KnobDragMode.verticalLinear.displayName,
          items:
              KnobDragMode.values
                  .map((KnobDragMode k) => k.displayName)
                  .toList(),
          onChanged: (String? val) {
            if (val != null) {
              final mode = KnobDragMode.values.firstWhere(
                (KnobDragMode k) => k.displayName == val,
              );
              TactileRotaryKnob.activeDefaultDragMode = mode;
              updateState(() {
                _prefs = _prefs.copyWith(
                  display: display.copyWith(knobDragMode: mode),
                );
              });
            }
          },
        ),
        const SizedBox(height: 10),
        _buildDropdownRow(
          key: const Key('pref_display_framerate_dropdown'),
          label: 'Animation Framerate Target',
          value: display.frameRate.displayName,
          defaultValue: FrameRateTarget.fps60.displayName,
          items:
              FrameRateTarget.values
                  .map((FrameRateTarget f) => f.displayName)
                  .toList(),
          onChanged: (String? val) {
            if (val != null) {
              final fps = FrameRateTarget.values.firstWhere(
                (FrameRateTarget f) => f.displayName == val,
              );
              updateState(() {
                _prefs = _prefs.copyWith(
                  display: display.copyWith(frameRate: fps),
                );
              });
              unawaited(
                widget.controller?.preferencesVm.setFpsCap(fps.targetFps) ??
                    Future<void>.value(),
              );
            }
          },
        ),
        const SizedBox(height: 10),
        _buildSwitchRow(
          title: 'Double-Click Reset to Default',
          subtitle:
              'Double-clicking knobs and faders snaps to default factory value',
          value: display.doubleClickResetToDefault,
          defaultValue: true,
          onChanged: (bool val) {
            TactileRotaryKnob.activeDefaultDoubleClickReset = val;
            TactileLogFader.activeDefaultDoubleClickReset = val;
            updateState(() {
              _prefs = _prefs.copyWith(
                display: display.copyWith(doubleClickResetToDefault: val),
              );
            });
          },
        ),
        _buildSwitchRow(
          title: 'Multitouch Gesture Faders',
          subtitle:
              'Allows adjusting multiple mixer faders simultaneously on touchscreen',
          value: display.enableTouchGestures,
          defaultValue: true,
          onChanged: (bool val) {
            TactileLogFader.activeDefaultEnableTouchGestures = val;
            updateState(() {
              _prefs = _prefs.copyWith(
                display: display.copyWith(enableTouchGestures: val),
              );
            });
          },
        ),
        if (widget.controller != null) ...<Widget>[
          const SizedBox(height: 16),
          _buildSectionTitle('Code Pad & Live Coding'),
          const SizedBox(height: 8),
          KeyedSubtree(
            key: CodePadConstants.prefCodeFirstSwitchKey,
            child: _buildSwitchRow(
              title: 'Start in Code-First Mode',
              subtitle:
                  'Open directly into the full-stage live-coding pad (also available via ?mode=code)',
              value: widget.controller!.preferencesVm.startInCodeFirstMode,
              defaultValue: false,
              onChanged: (bool val) {
                final ctrl = widget.controller!;
                unawaited(
                  ctrl.preferencesVm.updateEditorPreferences(
                    startInCodeFirstMode: val,
                  ),
                );
                ctrl.setCodePadLayoutMode(
                  val ? CodePadLayoutMode.fullStage : CodePadLayoutMode.split,
                );
                updateState(() {});
              },
            ),
          ),
          KeyedSubtree(
            key: CodePadConstants.prefInlinePlayheadSwitchKey,
            child: _buildSwitchRow(
              title: 'Inline Code Playhead',
              subtitle:
                  'Show a 60 FPS sweeping playhead and active token glow across patterns during playback',
              value: widget.controller!.preferencesVm.editorInlinePlayhead,
              defaultValue: true,
              onChanged: (bool val) {
                unawaited(
                  widget.controller!.preferencesVm.updateEditorPreferences(
                    inlinePlayhead: val,
                  ),
                );
                updateState(() {});
              },
            ),
          ),
          const SizedBox(height: 8),
          _buildDropdownRow(
            key: CodePadConstants.prefInlineVizDropdownKey,
            label: 'Inline Code Visualizers',
            value: widget.controller!.preferencesVm.editorInlineVizMode.label,
            defaultValue: CodePadInlineVizMode.compact.label,
            items:
                CodePadInlineVizMode.values
                    .map((CodePadInlineVizMode m) => m.label)
                    .toList(),
            onChanged: (String? val) {
              if (val == null) return;
              final mode = CodePadInlineVizMode.values.firstWhere(
                (CodePadInlineVizMode m) => m.label == val,
              );
              unawaited(
                widget.controller!.preferencesVm.updateEditorPreferences(
                  inlineVizMode: mode,
                ),
              );
              updateState(() {});
            },
          ),
        ],
      ],
    );
  }

  Widget _buildThemeTab() {
    final theme = _prefs.theme;
    final studioTheme = _studioTheme;
    final size = MediaQuery.sizeOf(context);
    final isCompactTheme = size.width < 520.0 || size.height < 720.0;
    return ListView(
      children: <Widget>[
        _buildSectionTitle('Studio Theme & Color Palettes'),
        SizedBox(height: isCompactTheme ? 8 : 16),
        ...StudioThemePreset.values.map((StudioThemePreset preset) {
          final isSelected = theme.themePreset == preset;
          return InkWell(
            onTap: _bindTapWithDoubleTap(
              'theme_card_${preset.name}',
              onTap: () {
                final matchedMode =
                    StudioThemeMode.values
                        .where((m) => m.name == preset.name)
                        .firstOrNull;
                if (matchedMode != null) {
                  widget.controller?.setTheme(matchedMode);
                }
                updateState(
                  () =>
                      _prefs = _prefs.copyWith(
                        theme: theme.copyWith(themePreset: preset),
                      ),
                );
              },
              onDoubleTap: () {
                widget.controller?.setTheme(StudioThemeMode.nordicObsidian);
                updateState(
                  () =>
                      _prefs = _prefs.copyWith(
                        theme: theme.copyWith(
                          themePreset: StudioThemePreset.nordicObsidian,
                        ),
                      ),
                );
              },
            ),
            borderRadius: BorderRadius.circular(5.0),
            child: Container(
              key: Key('pref_theme_card_${preset.name}'),
              margin: EdgeInsets.only(bottom: isCompactTheme ? 6 : 10),
              padding: EdgeInsets.symmetric(
                horizontal: isCompactTheme ? 10 : 14,
                vertical: isCompactTheme ? 7 : 14,
              ),
              decoration: BoxDecoration(
                color:
                    isSelected
                        ? studioTheme.interactiveSurface
                        : studioTheme.card,
                borderRadius: BorderRadius.circular(5.0),
                border:
                    isSelected
                        ? Border.all(color: _activeCyan, width: 0.8)
                        : null,
              ),
              child: Row(
                children: <Widget>[
                  Container(
                    width: isCompactTheme ? 28 : 36,
                    height: isCompactTheme ? 28 : 36,
                    decoration: BoxDecoration(
                      color: preset.backgroundColor,
                      shape: BoxShape.circle,
                    ),
                    child: Center(
                      child: Container(
                        width: isCompactTheme ? 11 : 14,
                        height: isCompactTheme ? 11 : 14,
                        decoration: BoxDecoration(
                          color: preset.accentColor,
                          shape: BoxShape.circle,
                        ),
                      ),
                    ),
                  ),
                  SizedBox(width: isCompactTheme ? 10 : 14),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        Container(
                          key: Key('pref_theme_title_badge_${preset.name}'),
                          height: isCompactTheme ? 17.0 : 20.0,
                          padding: const EdgeInsets.symmetric(horizontal: 6.0),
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
                              preset.displayName,
                              style: TextStyle(
                                fontSize: 11.5,
                                height: 1.0,
                                fontWeight: FontWeight.bold,
                                color:
                                    isSelected
                                        ? _activeCyan
                                        : studioTheme.primaryText,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                              ),
                            ),
                          ),
                        ),
                        SizedBox(height: isCompactTheme ? 1 : 3),
                        Container(
                          key: Key('pref_theme_desc_badge_${preset.name}'),
                          height: isCompactTheme ? 15.0 : 18.0,
                          padding: const EdgeInsets.symmetric(horizontal: 6.0),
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
                                Flexible(
                                  child: Text(
                                    preset.description,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontSize: 10.5,
                                      height: 1.0,
                                      color: studioTheme.secondaryText,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                    ),
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                  if (isSelected)
                    TonaSvgIcon(
                      TonaIcon.checkCircle,
                      color: _activeCyan,
                      size: 20,
                    ),
                ],
              ),
            ),
          );
        }),
      ],
    );
  }

  Widget _buildFooter(BuildContext context, {bool isCompact = false}) {
    final studioTheme = _studioTheme;
    return Container(
      padding: EdgeInsets.symmetric(
        horizontal: isCompact ? 12 : 24,
        vertical: isCompact ? 10 : 14,
      ),
      decoration: BoxDecoration(
        color: studioTheme.card,
        borderRadius: const BorderRadius.only(
          bottomLeft: Radius.circular(10.0),
          bottomRight: Radius.circular(10.0),
        ),
      ),
      child: Row(
        children: <Widget>[
          TextButton(
            key: const Key('pref_reset_defaults_btn'),
            style: TextButton.styleFrom(
              foregroundColor: studioTheme.secondaryText,
              backgroundColor: studioTheme.interactiveSurface,
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
              visualDensity: VisualDensity.compact,
              padding: EdgeInsets.symmetric(
                horizontal: isCompact ? 10 : 14,
                vertical: isCompact ? 8 : 12,
              ),
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(5.0),
                side: BorderSide.none,
              ),
            ),
            onPressed: _resetAllPreferencesToDefaults,
            child: Text(
              isCompact ? 'Reset' : 'Reset Defaults',
              style: TextStyle(
                color: studioTheme.secondaryText,
                height: 1.0,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
          const Spacer(),
          OutlinedButton(
            key: const Key('pref_cancel_btn'),
            style: OutlinedButton.styleFrom(
              foregroundColor: studioTheme.primaryText,
              backgroundColor: studioTheme.interactiveSurface,
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
              visualDensity: VisualDensity.compact,
              side: BorderSide.none,
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(5.0),
              ),
              padding: EdgeInsets.symmetric(
                horizontal: isCompact ? 12 : 16,
                vertical: isCompact ? 8 : 12,
              ),
            ),
            onPressed: () => _handleCancelAndClose(context),
            child: Text(
              'Cancel',
              style: TextStyle(
                height: 1.0,
                color: studioTheme.primaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
          SizedBox(width: isCompact ? 8 : 12),
          ElevatedButton(
            key: const Key('pref_save_apply_btn'),
            style: ElevatedButton.styleFrom(
              backgroundColor: _activeCyan,
              foregroundColor:
                  (studioTheme.mode == StudioThemeMode.abletonLight ||
                          studioTheme.background.computeLuminance() > 0.45)
                      ? Colors.white
                      : Colors.black,
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
              visualDensity: VisualDensity.compact,
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(5.0),
                side: BorderSide(color: _activeCyan, width: 0.8),
              ),
              padding: EdgeInsets.symmetric(
                horizontal: isCompact ? 14 : 24,
                vertical: isCompact ? 8 : 12,
              ),
            ),
            onPressed: () {
              final mergedBindings = <String, String>{
                ..._prefs.user.customKeyBindings,
                ..._keymapEngine.customActionBindings,
              };
              final enabledOutputs = List<bool>.generate(
                4,
                (int r) => List<int>.generate(
                  4,
                  (int c) => c,
                ).any((int c) => _routingMatrix.contains('${r}_$c')),
              );
              final canonicalProfileName =
                  _keymapEngine.activeProfile.displayName;
              _prefs = _prefs.copyWith(
                audio: _prefs.audio.copyWith(
                  channelRoutingMatrix: Set<String>.from(_routingMatrix),
                  enabledOutputChannels: enabledOutputs,
                ),
                display: _prefs.display.copyWith(
                  keymapProfile: canonicalProfileName,
                ),
                user: _prefs.user.copyWith(
                  keymapProfile: canonicalProfileName,
                  customKeyBindings: mergedBindings,
                ),
              );
              TactileRotaryKnob.activeDefaultDragMode =
                  _prefs.display.knobDragMode;
              TactileRotaryKnob.activeDefaultDoubleClickReset =
                  _prefs.display.doubleClickResetToDefault;
              TactileLogFader.activeDefaultDoubleClickReset =
                  _prefs.display.doubleClickResetToDefault;
              TactileLogFader.activeDefaultEnableTouchGestures =
                  _prefs.display.enableTouchGestures;
              final ctrl = widget.controller;
              if (ctrl != null) {
                ctrl.toggleLinkSync(_prefs.midi.enableAbletonLink);
                ctrl.setActiveSessionRole(_prefs.collab.defaultSessionRole);
                ctrl.keymapController.setProfile(
                  _keymapEngine.activeProfile.toPreset,
                );
                ctrl.updatePreferences(_prefs);
              }
              widget.onSavePreferences(_prefs);
              final nav = Navigator.maybeOf(context);
              if (nav != null && nav.canPop()) {
                nav.pop(_prefs);
              }
            },
            child: Text(
              isCompact ? 'Save' : 'Save & Apply',
              style: TextStyle(
                fontSize: 12.0,
                height: 1.0,
                fontWeight: FontWeight.w700,
                color:
                    (studioTheme.mode == StudioThemeMode.abletonLight ||
                            studioTheme.background.computeLuminance() > 0.45)
                        ? Colors.white
                        : Colors.black,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildSectionTitle(String title) {
    return Align(
      alignment: Alignment.centerLeft,
      child: Container(
        key: Key('pref_section_title_badge_$title'),
        height: 22.0,
        padding: const EdgeInsets.symmetric(horizontal: 8.0),
        decoration: BoxDecoration(
          color: Colors.transparent,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(color: Colors.transparent, width: 0.8),
        ),
        child: Center(
          widthFactor: 1.0,
          child: Text(
            title,
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 11.0,
              height: 1.0,
              fontWeight: FontWeight.w700,
              color: _studioTheme.secondaryText,
              letterSpacing: 0.2,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildDropdownRow({
    Key? key,
    required String label,
    required String value,
    required List<String> items,
    required ValueChanged<String?> onChanged,
    String? defaultValue,
  }) {
    final studioTheme = _studioTheme;
    return Row(
      key: key,
      children: <Widget>[
        Expanded(
          flex: 2,
          child: Align(
            alignment: Alignment.centerLeft,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: () => onChanged(defaultValue ?? items.first),
              child: Container(
                key: Key('pref_dropdown_label_badge_$label'),
                height: 28.0,
                padding: const EdgeInsets.symmetric(horizontal: 8.0),
                decoration: BoxDecoration(
                  color: Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: Colors.transparent, width: 0.8),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    label,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 11.5,
                      height: 1.0,
                      color: studioTheme.primaryText,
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
        Expanded(
          flex: 3,
          child: Container(
            height: 28.0,
            alignment: Alignment.centerLeft,
            padding: const EdgeInsets.symmetric(horizontal: 10),
            decoration: BoxDecoration(
              color: studioTheme.card,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: DropdownButtonHideUnderline(
              child: DropdownButton<String>(
                value: items.contains(value) ? value : items.first,
                dropdownColor: studioTheme.card,
                isExpanded: true,
                isDense: true,
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 11.5,
                  color: studioTheme.primaryText,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
                items:
                    items
                        .map(
                          (String e) => DropdownMenuItem<String>(
                            value: e,
                            child: Align(
                              alignment: Alignment.centerLeft,
                              child: Container(
                                key: Key(
                                  'pref_dropdown_item_badge_${label}_$e',
                                ),
                                height: 18.0,
                                padding: const EdgeInsets.symmetric(
                                  horizontal: 6.0,
                                ),
                                decoration: BoxDecoration(
                                  color: Colors.transparent,
                                  borderRadius: BorderRadius.circular(5.0),
                                  border: Border.all(
                                    color: Colors.transparent,
                                    width: 0.8,
                                  ),
                                ),
                                child: Align(
                                  alignment: Alignment.centerLeft,
                                  widthFactor: 1.0,
                                  child: Text(
                                    e,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 10.5,
                                      height: 1.0,
                                      color: studioTheme.primaryText,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                    ),
                                  ),
                                ),
                              ),
                            ),
                          ),
                        )
                        .toList(),
                onChanged: onChanged,
              ),
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildSliderRow({
    required String label,
    required double value,
    required double min,
    required double max,
    required int divisions,
    required String unit,
    required String displayValue,
    required String badgeText,
    required ValueChanged<double> onChanged,
    double? defaultValue,
  }) {
    final studioTheme = _studioTheme;
    final isCompact = MediaQuery.sizeOf(context).width < 600.0;
    final badgeHPad = isCompact ? 3.0 : 8.0;
    void handleReset() => onChanged(defaultValue ?? min);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Row(
          children: <Widget>[
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: handleReset,
              child: Container(
                key: Key('pref_slider_label_badge_$label'),
                height: 22.0,
                padding: EdgeInsets.symmetric(horizontal: badgeHPad),
                decoration: BoxDecoration(
                  color: Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(color: Colors.transparent, width: 0.8),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    label,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 11.5,
                      height: 1.0,
                      color: studioTheme.primaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ),
              ),
            ),
            const SizedBox(width: 4.0),
            Expanded(
              child: Align(
                alignment: Alignment.centerRight,
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: handleReset,
                  child: Container(
                    key: Key('pref_slider_badge_$label'),
                    height: 22.0,
                    padding: EdgeInsets.symmetric(horizontal: badgeHPad),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    child: Center(
                      widthFactor: 1.0,
                      child: Text(
                        badgeText,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontSize: 11,
                          height: 1.0,
                          color: _activeCyan,
                          fontWeight: FontWeight.w600,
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
        SliderTheme(
          data: SliderTheme.of(context).copyWith(
            overlayShape: SliderComponentShape.noOverlay,
            trackHeight: 3.0,
            thumbShape: const RoundSliderThumbShape(enabledThumbRadius: 6.0),
          ),
          child: Slider(
            value: value,
            min: min,
            max: max,
            divisions: divisions,
            activeColor: _activeCyan,
            inactiveColor: studioTheme.divider,
            onChanged: onChanged,
          ),
        ),
      ],
    );
  }

  Widget _buildTextFieldRow({
    required String label,
    required String value,
    required ValueChanged<String> onChanged,
    String? defaultValue,
    bool obscureText = false,
    String? hintText,
  }) {
    final studioTheme = _studioTheme;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap:
              defaultValue != null ? () => onChanged(defaultValue) : null,
          child: Container(
            key: Key('pref_textfield_label_badge_$label'),
            height: 20.0,
            padding: const EdgeInsets.symmetric(horizontal: 6.0),
            decoration: _kPrefTransparentBadgeDeco,
            child: Center(
              widthFactor: 1.0,
              child: Text(
                label,
                style: TextStyle(
                  fontSize: 11.5,
                  height: 1.0,
                  color: studioTheme.primaryText,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
              ),
            ),
          ),
        ),
        const SizedBox(height: 4),
        StudioTextInputRegion(
          child: _PrefSyncedTextField(
            label: label,
            value: value,
            studioTheme: studioTheme,
            activeCyan: _activeCyan,
            obscureText: obscureText,
            hintText: hintText,
            onChanged: onChanged,
          ),
        ),
      ],
    );
  }
}

class _PrefSyncedTextField extends StatefulWidget {
  const _PrefSyncedTextField({
    required this.label,
    required this.value,
    required this.studioTheme,
    required this.activeCyan,
    required this.onChanged,
    this.obscureText = false,
    this.hintText,
  });

  final String label;
  final String value;
  final StudioThemeData studioTheme;
  final Color activeCyan;
  final ValueChanged<String> onChanged;
  final bool obscureText;
  final String? hintText;

  @override
  State<_PrefSyncedTextField> createState() => _PrefSyncedTextFieldState();
}

class _PrefSyncedTextFieldState extends State<_PrefSyncedTextField> {
  late final TextEditingController _controller;

  @override
  void initState() {
    super.initState();
    _controller = TextEditingController(text: widget.value);
  }

  @override
  void didUpdateWidget(covariant _PrefSyncedTextField oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.value != oldWidget.value && _controller.text != widget.value) {
      _controller.text = widget.value;
    }
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final studioTheme = widget.studioTheme;
    return TextFormField(
      key: ValueKey<String>('pref_textfield_${widget.label}'),
      controller: _controller,
      obscureText: widget.obscureText,
      selectionControls: EmptyTextSelectionControls(),
      style: TextStyle(
        fontSize: 13,
        color: studioTheme.primaryText,
        fontFamily: AppConstants.monoFontFamily,
        fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
      ),
      decoration: InputDecoration(
        isDense: true,
        filled: true,
        fillColor: studioTheme.background,
        hintText: widget.hintText,
        hintStyle: TextStyle(
          fontSize: 12,
          color: studioTheme.secondaryText,
          fontFamily: AppConstants.monoFontFamily,
          fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
        ),
        contentPadding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
        border: OutlineInputBorder(
          borderRadius: BorderRadius.circular(5.0),
          borderSide: BorderSide.none,
        ),
        enabledBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(5.0),
          borderSide: BorderSide.none,
        ),
        focusedBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(5.0),
          borderSide: BorderSide(color: widget.activeCyan, width: 0.8),
        ),
      ),
      onChanged: widget.onChanged,
    );
  }
}
