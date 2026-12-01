part of 'drum_and_euclidean_matrix_panel.dart';

/// Interactive 16-Pad 4×4 Multi-Pad `DrumRack` Editor with per-pad sample drop
/// (`DragTarget<BrowserItem>`), choke groups (`Off`, `Grp 1..4`), gain, pan, tune,
/// and per-pad Mute (`M`) / Solo (`S`) + live `DrumRackNode` audition (`M39.8` / `M41.9`).
class DrumRackPadEditorView extends StatelessWidget {
  const DrumRackPadEditorView({
    required this.controller,
    required this.rackId,
    super.key,
  });

  final TonaStudioController controller;
  final String rackId;

  void _auditionPadIfAudible(
    DrumRackPadModel pad,
    List<DrumRackPadModel> pads,
  ) {
    if (!DrumSequencerCodec.isPadAudible(pad, pads)) return;
    controller.auditionNote(
      pitch: pad.midiNote,
      instrumentId: rackId,
      velocity: 0.90,
    );
  }

  @override
  Widget build(BuildContext context) {
    final studioTheme = DrumMatrixTouchStudio._resolveDrumMatrixTheme(
      context,
      controller,
    );
    final isLightMode =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final activeAmber =
        isLightMode ? const Color(0xFF92400E) : AppConstants.accentAmber;
    final activeTeal =
        isLightMode ? const Color(0xFF0F766E) : AppConstants.accentTeal;

    final pads = DrumSequencerCodec.drumRackPadsFromLens(
      controller.lens,
      rackId,
    );
    final selectedIdx = controller.detailEditor.selectedDrumRackPadIndex.clamp(
      0,
      15,
    );
    final selectedPad = pads[selectedIdx];
    final availableSamples = controller.allAvailableSamples;

    return Container(
      key: const Key('drum_rack_pad_editor_root'),
      color: studioTheme.background,
      padding: const EdgeInsets.symmetric(vertical: 4.0),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          // 4x4 MPC Pad Grid (rows top-to-bottom: 12..15, 8..11, 4..7, 0..3)
          Expanded(
            flex: 3,
            child: Column(
              children: <Widget>[
                for (int row = 3; row >= 0; row--)
                  Expanded(
                    child: Padding(
                      padding: const EdgeInsets.only(bottom: 4.0),
                      child: Row(
                        children: <Widget>[
                          for (int col = 0; col < 4; col++)
                            Expanded(
                              child: Padding(
                                padding: EdgeInsets.only(
                                  right: col < 3 ? 4.0 : 0.0,
                                ),
                                child: _buildPadTile(
                                  pad: pads[row * 4 + col],
                                  allPads: pads,
                                  isSelected: (row * 4 + col) == selectedIdx,
                                  studioTheme: studioTheme,
                                  isLightMode: isLightMode,
                                  activeCyan: activeCyan,
                                  activeAmber: activeAmber,
                                  activeTeal: activeTeal,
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
          const SizedBox(width: 8.0),
          // Selected Pad Inspector (Mute/Solo, Sample, Choke Group, Gain, Pan, Tune)
          Expanded(
            flex: 2,
            child: Container(
              key: const Key('drum_rack_pad_inspector'),
              padding: const EdgeInsets.all(8.0),
              decoration: BoxDecoration(
                color: studioTheme.surface,
                borderRadius: BorderRadius.circular(5.0),
              ),
              child: SingleChildScrollView(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    Row(
                      children: <Widget>[
                        TonaSvgIcon(
                          TonaIcon.drum,
                          size: 13.0,
                          color: studioTheme.secondaryText,
                        ),
                        const SizedBox(width: 5.0),
                        Expanded(
                          child: Text(
                            'Pad ${selectedPad.padIndex + 1} · ${selectedPad.noteName} · ${selectedPad.voiceName}',
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 11.0,
                              fontWeight: FontWeight.w700,
                              color: studioTheme.primaryText,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                        ),
                        SequencerActionPillButton(
                          key: const Key('drum_rack_pad_mute_btn'),
                          label: 'M',
                          fixedWidth: 22.0,
                          tooltip: 'Mute Pad ${selectedPad.noteName}',
                          accentColor:
                              selectedPad.muted
                                  ? activeAmber
                                  : AppConstants.secondaryText,
                          onTap:
                              () => controller.toggleDrumRackPadMute(
                                rackId: rackId,
                                padIndex: selectedPad.padIndex,
                              ),
                        ),
                        const SizedBox(width: 3.0),
                        SequencerActionPillButton(
                          key: const Key('drum_rack_pad_solo_btn'),
                          label: 'S',
                          fixedWidth: 22.0,
                          tooltip: 'Solo Pad ${selectedPad.noteName}',
                          accentColor:
                              selectedPad.soloed
                                  ? activeCyan
                                  : AppConstants.secondaryText,
                          onTap:
                              () => controller.toggleDrumRackPadSolo(
                                rackId: rackId,
                                padIndex: selectedPad.padIndex,
                              ),
                        ),
                        const SizedBox(width: 4.0),
                        SequencerActionPillButton(
                          key: const Key('drum_rack_pad_audition_btn'),
                          label: 'Hit',
                          icon: TonaIcon.play,
                          onTap: () => _auditionPadIfAudible(selectedPad, pads),
                        ),
                      ],
                    ),
                    const SizedBox(height: 6.0),
                    // Sample binding display & quick picker
                    Row(
                      children: <Widget>[
                        Text(
                          'Sample',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            fontWeight: FontWeight.w600,
                            color: studioTheme.secondaryText,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                        const SizedBox(width: 6.0),
                        Expanded(
                          child: Container(
                            key: const Key('drum_rack_pad_sample_badge'),
                            height: 24.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 6.0,
                            ),
                            decoration: BoxDecoration(
                              color: studioTheme.card,
                              borderRadius: BorderRadius.circular(5.0),
                            ),
                            alignment: Alignment.centerLeft,
                            child: DropdownButtonHideUnderline(
                              child: DropdownButton<String>(
                                key: const Key('drum_rack_pad_sample_picker'),
                                isExpanded: true,
                                isDense: true,
                                icon: TonaSvgIcon(
                                  TonaIcon.chevronDown,
                                  size: 12.0,
                                  color: studioTheme.secondaryText,
                                ),
                                dropdownColor: studioTheme.surface,
                                value:
                                    availableSamples.any(
                                          (StudioSampleCatalogEntry s) =>
                                              s.fileName ==
                                              selectedPad.samplePath,
                                        )
                                        ? selectedPad.samplePath
                                        : null,
                                hint: Text(
                                  availableSamples
                                          .where(
                                            (StudioSampleCatalogEntry s) =>
                                                s.fileName ==
                                                selectedPad.samplePath,
                                          )
                                          .map(
                                            (StudioSampleCatalogEntry s) =>
                                                s.title,
                                          )
                                          .firstOrNull ??
                                      selectedPad.samplePath ??
                                      'Drop audio or choose...',
                                  overflow: TextOverflow.ellipsis,
                                  style: TextStyle(
                                    fontFamily: AppConstants.monoFontFamily,
                                    fontSize: 10.0,
                                    color:
                                        selectedPad.samplePath != null
                                            ? activeTeal
                                            : studioTheme.secondaryText,
                                    fontFeatures: const <FontFeature>[
                                      FontFeature.tabularFigures(),
                                    ],
                                  ),
                                ),
                                items: <DropdownMenuItem<String>>[
                                  for (final s in availableSamples)
                                    DropdownMenuItem<String>(
                                      value: s.fileName,
                                      child: Text(
                                        s.title,
                                        overflow: TextOverflow.ellipsis,
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.0,
                                          color: studioTheme.primaryText,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                        ),
                                      ),
                                    ),
                                ],
                                onChanged: (String? chosen) {
                                  if (chosen != null && chosen.isNotEmpty) {
                                    controller.bindDrumRackPadSample(
                                      rackId: rackId,
                                      padIndex: selectedPad.padIndex,
                                      samplePath: chosen,
                                    );
                                  }
                                },
                              ),
                            ),
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 6.0),
                    // Choke Group selector (Off, Grp 1..4)
                    Row(
                      children: <Widget>[
                        Text(
                          'Choke',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            fontWeight: FontWeight.w600,
                            color: studioTheme.secondaryText,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                        const SizedBox(width: 6.0),
                        Expanded(
                          child: SingleChildScrollView(
                            scrollDirection: Axis.horizontal,
                            child: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: <Widget>[
                                for (int grp = 0; grp <= 4; grp++)
                                  Padding(
                                    padding: const EdgeInsets.only(right: 3.0),
                                    child: SequencerActionPillButton(
                                      key: Key('drum_rack_choke_btn_$grp'),
                                      label: grp == 0 ? 'Off' : 'Grp $grp',
                                      accentColor:
                                          selectedPad.chokeGroup == grp
                                              ? activeAmber
                                              : AppConstants.secondaryText,
                                      onTap:
                                          () => controller.setDrumRackPadParams(
                                            rackId: rackId,
                                            padIndex: selectedPad.padIndex,
                                            chokeGroup: grp,
                                          ),
                                    ),
                                  ),
                              ],
                            ),
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 6.0),
                    _buildPadSliderRow(
                      context: context,
                      sliderKey: const Key('drum_rack_pad_gain_slider'),
                      label: 'Gain',
                      valueText: '${(selectedPad.gain * 100).round()}%',
                      value: selectedPad.gain.clamp(0.0, 2.0),
                      min: 0.0,
                      max: 2.0,
                      activeColor: activeCyan,
                      studioTheme: studioTheme,
                      onChanged:
                          (double v) => controller.setDrumRackPadParams(
                            rackId: rackId,
                            padIndex: selectedPad.padIndex,
                            gain: v,
                          ),
                    ),
                    _buildPadSliderRow(
                      context: context,
                      sliderKey: const Key('drum_rack_pad_pan_slider'),
                      label: 'Pan',
                      valueText:
                          selectedPad.pan.abs() < 0.02
                              ? 'C'
                              : '${(selectedPad.pan.abs() * 100).round()}${selectedPad.pan < 0 ? 'L' : 'R'}',
                      value: selectedPad.pan.clamp(-1.0, 1.0),
                      min: -1.0,
                      max: 1.0,
                      activeColor: activeTeal,
                      studioTheme: studioTheme,
                      onChanged:
                          (double v) => controller.setDrumRackPadParams(
                            rackId: rackId,
                            padIndex: selectedPad.padIndex,
                            pan: v,
                          ),
                    ),
                    _buildPadSliderRow(
                      context: context,
                      sliderKey: const Key('drum_rack_pad_tune_slider'),
                      label: 'Tune',
                      valueText:
                          '${((selectedPad.tune - 0.5) * 24.0).round()}st',
                      value: selectedPad.tune.clamp(0.0, 1.5),
                      min: 0.0,
                      max: 1.5,
                      activeColor: activeAmber,
                      studioTheme: studioTheme,
                      onChanged:
                          (double v) => controller.setDrumRackPadParams(
                            rackId: rackId,
                            padIndex: selectedPad.padIndex,
                            tune: v,
                          ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildPadTile({
    required DrumRackPadModel pad,
    required List<DrumRackPadModel> allPads,
    required bool isSelected,
    required StudioThemeData studioTheme,
    required bool isLightMode,
    required Color activeCyan,
    required Color activeAmber,
    required Color activeTeal,
  }) {
    return DragTarget<BrowserItem>(
      key: Key('drum_rack_pad_drop_target_${pad.padIndex}'),
      onWillAcceptWithDetails: (DragTargetDetails<BrowserItem> details) {
        final item = details.data;
        return item.tab == BrowserTab.samples ||
            (item.samplePath != null && item.samplePath!.isNotEmpty);
      },
      onAcceptWithDetails: (DragTargetDetails<BrowserItem> details) {
        final item = details.data;
        final path =
            (item.samplePath != null && item.samplePath!.isNotEmpty)
                ? item.samplePath!
                : item.name;
        controller.detailEditor.selectDrumRackPad(pad.padIndex);
        controller.bindDrumRackPadSample(
          rackId: rackId,
          padIndex: pad.padIndex,
          samplePath: path,
        );
      },
      builder: (
        BuildContext context,
        List<BrowserItem?> candidateData,
        List<Object?> rejectedData,
      ) {
        final isHoveringDrop = candidateData.isNotEmpty;
        final hasSample = pad.samplePath != null && pad.samplePath!.isNotEmpty;
        final isAudible = DrumSequencerCodec.isPadAudible(pad, allPads);
        return TonaZeroLatencyTap.ink(
          gestureKey: Key('drum_rack_pad_${pad.padIndex}'),
          borderRadius: BorderRadius.circular(5.0),
          onTap: () {
            controller.detailEditor.selectDrumRackPad(pad.padIndex);
            _auditionPadIfAudible(pad, allPads);
          },
          child: Container(
            padding: const EdgeInsets.symmetric(horizontal: 5.0, vertical: 2.0),
            decoration: BoxDecoration(
              color:
                  isHoveringDrop
                      ? activeTeal.withValues(alpha: 0.28)
                      : isSelected
                      ? activeCyan.withValues(alpha: isLightMode ? 0.16 : 0.20)
                      : studioTheme.card,
              borderRadius: BorderRadius.circular(5.0),
              border:
                  isHoveringDrop
                      ? Border.all(color: activeTeal, width: 0.8)
                      : isSelected
                      ? Border.all(color: activeCyan, width: 0.8)
                      : null,
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    Flexible(
                      child: Text(
                        pad.noteName,
                        maxLines: 1,
                        overflow: TextOverflow.clip,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.05,
                          fontWeight: FontWeight.w700,
                          color:
                              isSelected
                                  ? activeCyan
                                  : studioTheme.secondaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ),
                    const Spacer(),
                    if (pad.chokeGroup > 0) ...<Widget>[
                      Text(
                        'G${pad.chokeGroup}',
                        key: Key('drum_rack_pad_choke_badge_${pad.padIndex}'),
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight: FontWeight.w700,
                          color: activeAmber,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                      const SizedBox(width: 2.5),
                    ],
                    _buildPadMiniToggle(
                      key: Key('drum_rack_pad_mute_${pad.padIndex}'),
                      label: 'M',
                      isActive: pad.muted,
                      activeColor: activeAmber,
                      studioTheme: studioTheme,
                      onTap:
                          () => controller.toggleDrumRackPadMute(
                            rackId: rackId,
                            padIndex: pad.padIndex,
                          ),
                    ),
                    const SizedBox(width: 2.0),
                    _buildPadMiniToggle(
                      key: Key('drum_rack_pad_solo_${pad.padIndex}'),
                      label: 'S',
                      isActive: pad.soloed,
                      activeColor: activeCyan,
                      studioTheme: studioTheme,
                      onTap:
                          () => controller.toggleDrumRackPadSolo(
                            rackId: rackId,
                            padIndex: pad.padIndex,
                          ),
                    ),
                  ],
                ),
                Text(
                  pad.displayLabel,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.05,
                    fontWeight: FontWeight.w600,
                    color:
                        !isAudible
                            ? studioTheme.secondaryText.withValues(alpha: 0.55)
                            : (hasSample
                                ? activeTeal
                                : studioTheme.primaryText),
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
              ],
            ),
          ),
        );
      },
    );
  }

  Widget _buildPadMiniToggle({
    required Key key,
    required String label,
    required bool isActive,
    required Color activeColor,
    required StudioThemeData studioTheme,
    required VoidCallback onTap,
  }) {
    return GestureDetector(
      key: key,
      behavior: HitTestBehavior.opaque,
      onTap: onTap,
      child: Container(
        width: 15.0,
        height: 15.0,
        alignment: Alignment.center,
        decoration: BoxDecoration(
          color:
              isActive
                  ? activeColor.withValues(alpha: 0.22)
                  : studioTheme.interactiveSurface,
          borderRadius: BorderRadius.circular(5.0),
        ),
        child: Text(
          label,
          style: TextStyle(
            fontFamily: AppConstants.monoFontFamily,
            fontSize: 10.0,
            height: 1.0,
            fontWeight: FontWeight.w700,
            color: isActive ? activeColor : studioTheme.secondaryText,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          ),
        ),
      ),
    );
  }

  Widget _buildPadSliderRow({
    required BuildContext context,
    required Key sliderKey,
    required String label,
    required String valueText,
    required double value,
    required double min,
    required double max,
    required Color activeColor,
    required StudioThemeData studioTheme,
    required ValueChanged<double> onChanged,
  }) {
    return SizedBox(
      height: 22.0,
      child: Row(
        children: <Widget>[
          SizedBox(
            width: 34.0,
            child: Text(
              label,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                fontWeight: FontWeight.w600,
                color: studioTheme.secondaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
          Expanded(
            child: SliderTheme(
              data: SliderTheme.of(context).copyWith(
                trackHeight: 2.0,
                thumbShape: const RoundSliderThumbShape(
                  enabledThumbRadius: 4.5,
                ),
                overlayShape: SliderComponentShape.noOverlay,
              ),
              child: _DrumPadLiveCommitSlider(
                sliderKey: sliderKey,
                value: value,
                min: min,
                max: max,
                activeColor: activeColor,
                inactiveColor: studioTheme.divider,
                onCommit: onChanged,
              ),
            ),
          ),
          SizedBox(
            width: 36.0,
            child: Text(
              valueText,
              textAlign: TextAlign.right,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                fontWeight: FontWeight.w600,
                color: studioTheme.primaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _DrumPadLiveCommitSlider extends StatefulWidget {
  const _DrumPadLiveCommitSlider({
    required this.sliderKey,
    required this.value,
    required this.min,
    required this.max,
    required this.activeColor,
    required this.inactiveColor,
    required this.onCommit,
  });

  final Key sliderKey;
  final double value;
  final double min;
  final double max;
  final Color activeColor;
  final Color inactiveColor;
  final ValueChanged<double> onCommit;

  @override
  State<_DrumPadLiveCommitSlider> createState() =>
      _DrumPadLiveCommitSliderState();
}

class _DrumPadLiveCommitSliderState extends State<_DrumPadLiveCommitSlider> {
  double? _dragValue;
  bool _isDragging = false;

  @override
  Widget build(BuildContext context) {
    return Slider(
      key: widget.sliderKey,
      value: (_dragValue ?? widget.value).clamp(widget.min, widget.max),
      min: widget.min,
      max: widget.max,
      activeColor: widget.activeColor,
      inactiveColor: widget.inactiveColor,
      onChangeStart: (double v) {
        if (mounted) {
          setState(() {
            _isDragging = true;
            _dragValue = v;
          });
        }
      },
      onChanged: (double v) {
        if (mounted) setState(() => _dragValue = v);
        if (!_isDragging) {
          widget.onCommit(v);
        }
      },
      onChangeEnd: (double v) {
        final wasDrag = _isDragging;
        if (mounted) {
          setState(() {
            _isDragging = false;
            _dragValue = null;
          });
        }
        if (wasDrag) {
          widget.onCommit(v);
        }
      },
    );
  }
}
