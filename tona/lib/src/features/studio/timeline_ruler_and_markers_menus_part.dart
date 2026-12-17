part of 'timeline_ruler_and_markers.dart';

extension _TimelineRulerAndMarkersMenusExt on _TimelineRulerAndMarkersState {
  Future<String?> _promptRulerRenameDialog(
    BuildContext ctx,
    String title,
    String initialValue,
    StudioThemeData st,
  ) async {
    final tc = TextEditingController(text: initialValue);
    final isLight = _isLightTheme(st);
    final cyan = isLight ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final fg = isLight ? Colors.white : Colors.black;
    final bdr = OutlineInputBorder(
      borderRadius: BorderRadius.circular(5.0),
      borderSide: BorderSide(color: st.divider, width: 0.8),
    );
    final ok = await showDialog<bool>(
      context: ctx,
      builder:
          (BuildContext dCtx) => AlertDialog(
            backgroundColor: st.surface,
            surfaceTintColor: Colors.transparent,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(10.0),
              side: BorderSide(color: st.divider, width: 0.8),
            ),
            title: Text(
              title,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 11.5,
                fontWeight: FontWeight.w700,
                color: st.primaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
            content: StudioTextInputRegion(
              child: TextField(
                controller: tc,
                selectionControls: EmptyTextSelectionControls(),
                onSubmitted: (_) => Navigator.of(dCtx).pop(true),
                style: TextStyle(
                  fontFamily: AppConstants.monoFontFamily,
                  fontSize: 12.0,
                  color: st.primaryText,
                  fontFeatures: const <FontFeature>[
                    FontFeature.tabularFigures(),
                  ],
                ),
                decoration: InputDecoration(
                  isDense: true,
                  filled: true,
                  fillColor: st.background,
                  contentPadding: const EdgeInsets.symmetric(
                    horizontal: 10.0,
                    vertical: 8.0,
                  ),
                  border: bdr,
                  enabledBorder: bdr,
                  focusedBorder: OutlineInputBorder(
                    borderRadius: BorderRadius.circular(5.0),
                    borderSide: BorderSide(color: cyan, width: 0.8),
                  ),
                ),
              ),
            ),
            actions: <Widget>[
              TextButton(
                onPressed: () => Navigator.of(dCtx).pop(false),
                style: TextButton.styleFrom(
                  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  visualDensity: VisualDensity.compact,
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                ),
                child: Text(
                  'Cancel',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 11.0,
                    color: st.secondaryText,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
              ),
              ElevatedButton(
                onPressed: () => Navigator.of(dCtx).pop(true),
                style: ElevatedButton.styleFrom(
                  backgroundColor: cyan,
                  foregroundColor: fg,
                  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  visualDensity: VisualDensity.compact,
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                ),
                child: Text(
                  'Rename',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 11.0,
                    fontWeight: FontWeight.w700,
                    color: fg,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                ),
              ),
            ],
          ),
    );
    final trimmed = tc.text.trim();
    tc.dispose();
    return (ok == true && trimmed.isNotEmpty) ? trimmed : null;
  }

  PopupMenuItem<String> _rulerPopupItem(
    String value,
    String label,
    StudioThemeData st, {
    bool enabled = true,
    Color? textColor,
  }) => PopupMenuItem<String>(
    value: value,
    enabled: enabled,
    height: 28.0,
    child: Text(
      label,
      style: TextStyle(
        fontFamily: AppConstants.monoFontFamily,
        fontSize: 10.5,
        fontWeight: FontWeight.w600,
        color:
            !enabled
                ? st.secondaryText.withValues(alpha: 0.45)
                : (textColor ?? st.primaryText),
        fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
      ),
    ),
  );

  Future<void> _openSectionContextMenu(
    BuildContext ctx,
    Offset globalPos,
    List<SectionLens> sections,
    int secIdx,
    SectionLens sec,
  ) async {
    final overlay =
        Overlay.of(ctx, rootOverlay: true).context.findRenderObject()
            as RenderBox?;
    if (overlay == null) return;
    final st = ArrangementOverviewMinimap.resolveEffectiveTheme(
      ctx,
      widget.controller.themeManager.theme,
      isScopeLightMode: _isScopeLightMode,
    );
    final cleanSecName = sec.name.replaceFirst('#', '').trim();
    final canDelete = sections.length > 1;
    final action = await showMenu<String>(
      context: ctx,
      popUpAnimationStyle: AnimationStyle.noAnimation,
      color: st.surface,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(5.0),
        side: BorderSide(color: st.divider, width: 0.8),
      ),
      position: RelativeRect.fromRect(
        globalPos & const Size(1.0, 1.0),
        Offset.zero & overlay.size,
      ),
      items: <PopupMenuEntry<String>>[
        _rulerPopupItem('add_after', 'Add Section After', st),
        _rulerPopupItem('rename', 'Rename Section', st),
        _rulerPopupItem('duplicate', 'Duplicate Section', st),
        _rulerPopupItem(
          'create_variation',
          'Create Variation (< #$cleanSecName)',
          st,
        ),
        _rulerPopupItem('resize_4', 'Resize to 4 Bars', st),
        _rulerPopupItem('resize_8', 'Resize to 8 Bars', st),
        _rulerPopupItem('loop', 'Loop Section', st),
        _rulerPopupItem(
          'delete',
          'Delete Section',
          st,
          enabled: canDelete,
          textColor: AppConstants.accentCoral,
        ),
        _rulerPopupItem('export_wav', 'Export Section (.wav)', st),
      ],
    );
    if (!ctx.mounted || action == null) return;
    final bpb = _beatsPerBar > 0.0 ? _beatsPerBar : 4.0;
    switch (action) {
      case 'add_after':
        widget.controller.dispatchStudioEvent(<String, Object?>{
          'event_kind': 'add_section',
          'name': 'section_${sections.length + 1}',
          'length_bars': 4.0,
        });
      case 'rename':
        final newName = await _promptRulerRenameDialog(
          ctx,
          'Rename Section',
          cleanSecName,
          st,
        );
        if (newName != null) {
          final cleanNew = newName.replaceFirst('#', '').trim();
          if (cleanNew.isNotEmpty) {
            widget.controller.dispatchStudioEvent(<String, Object?>{
              'event_kind': 'rename_section',
              'section_idx': secIdx,
              'old_name': sec.name,
              'new_name': cleanNew,
            });
          }
        }
      case 'duplicate':
        widget.controller.live.duplicateSection(
          sectionIdx: secIdx,
          newName: '${cleanSecName}_2',
        );
      case 'create_variation':
        widget.controller.createSectionVariation(sectionIdx: secIdx);
      case 'resize_4':
        widget.controller.live.resizeSection(
          sectionIdx: secIdx,
          newLengthBars: 4.0,
          newDurationBeats: 4.0 * bpb,
        );
      case 'resize_8':
        widget.controller.live.resizeSection(
          sectionIdx: secIdx,
          newLengthBars: 8.0,
          newDurationBeats: 8.0 * bpb,
        );
      case 'loop':
        final secEnd = sec.startBeat + math.max(1.0, sec.durationBeats);
        _updateLoopLive(sec.startBeat, secEnd);
        _commitLoop();
        if (!widget.controller.transport.loopEnabled) {
          widget.controller.toggleLoop();
        }
      case 'delete' when canDelete:
        widget.controller.dispatchStudioEvent(<String, Object?>{
          'event_kind': 'delete_section',
          'section_idx': secIdx,
          'name': sec.name,
        });
      case 'export_wav':
        await _exportSectionWav(sec.name);
    }
  }

  Future<void> _openMarkerContextMenu(
    BuildContext ctx,
    Offset globalPos,
    CueMarkerData marker,
  ) async {
    final overlay =
        Overlay.of(ctx, rootOverlay: true).context.findRenderObject()
            as RenderBox?;
    if (overlay == null) return;
    final st = ArrangementOverviewMinimap.resolveEffectiveTheme(
      ctx,
      widget.controller.themeManager.theme,
      isScopeLightMode: _isScopeLightMode,
    );
    final action = await showMenu<String>(
      context: ctx,
      popUpAnimationStyle: AnimationStyle.noAnimation,
      color: st.surface,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(5.0),
        side: BorderSide(color: st.divider, width: 0.8),
      ),
      position: RelativeRect.fromRect(
        globalPos & const Size(1.0, 1.0),
        Offset.zero & overlay.size,
      ),
      items: <PopupMenuEntry<String>>[
        _rulerPopupItem('rename', 'Rename Marker', st),
        _rulerPopupItem(
          'delete',
          'Delete Marker',
          st,
          textColor: AppConstants.accentCoral,
        ),
      ],
    );
    if (!ctx.mounted || action == null) return;
    if (action == 'rename') {
      final newName = await _promptRulerRenameDialog(
        ctx,
        'Rename Marker',
        marker.label,
        st,
      );
      if (newName != null) {
        widget.controller.upsertMarker(
          marker.beat,
          newName,
          oldBeat: marker.beat,
          oldLabel: marker.label,
        );
      }
    } else if (action == 'delete') {
      _resolveMarker(marker);
    }
  }

  Future<void> _openGridSubdivisionContextMenu(
    BuildContext ctx,
    Offset globalPos, {
    double? localDx,
  }) async {
    final overlay =
        Overlay.of(ctx, rootOverlay: true).context.findRenderObject()
            as RenderBox?;
    if (overlay == null) return;
    final st = ArrangementOverviewMinimap.resolveEffectiveTheme(
      ctx,
      widget.controller.themeManager.theme,
      isScopeLightMode: _isScopeLightMode,
    );
    final isLight = _isLightTheme(st);
    final cyan = isLight ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final curOverride = widget.controller.arranger.gridSubdivisionOverride;
    final tripletOn = widget.controller.tripletGridEnabled;
    final snapOn = widget.controller.magneticSnapEnabled;
    final meterChanges = widget.controller.songMeterChanges;
    final clickedBeat =
        localDx != null
            ? math.max(
              0.0,
              _scrollStartBeat + (localDx / math.max(1.0, _pxPerBeat)),
            )
            : _scrollStartBeat;
    final clickedBar =
        resolveMeterBarSpanAtBeat(
          beat: clickedBeat,
          baseTimeSignature: widget.controller.transport.timeSignature,
          meterChanges: meterChanges,
        ).barNumber;
    final hasExistingMeter = meterChanges.any((m) => m.bar == clickedBar);
    String mark(bool active, String lbl) => active ? '✓ $lbl' : '  $lbl';
    final action = await showMenu<String>(
      context: ctx,
      popUpAnimationStyle: AnimationStyle.noAnimation,
      color: st.surface,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(5.0),
        side: BorderSide(color: st.divider, width: 0.8),
      ),
      position: RelativeRect.fromRect(
        globalPos & const Size(1.0, 1.0),
        Offset.zero & overlay.size,
      ),
      items: <PopupMenuEntry<String>>[
        PopupMenuItem<String>(
          key: const Key('ruler_add_meter_change_item'),
          value: 'add_meter',
          height: 28.0,
          child: Text(
            hasExistingMeter
                ? 'Edit Time Signature at Bar $clickedBar…'
                : 'Add Time Signature Change at Bar $clickedBar…',
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.5,
              fontWeight: FontWeight.w600,
              color: st.primaryText,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
        ),
        if (hasExistingMeter)
          PopupMenuItem<String>(
            key: const Key('ruler_delete_meter_change_item'),
            value: 'delete_meter',
            height: 28.0,
            child: Text(
              'Delete Time Signature at Bar $clickedBar',
              style: const TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.5,
                fontWeight: FontWeight.w600,
                color: AppConstants.accentCoral,
                fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
        const PopupMenuDivider(height: 6.0),
        _rulerPopupItem(
          'adaptive',
          mark(curOverride == null, 'Adaptive Grid (Zoom)'),
          st,
          textColor: curOverride == null ? cyan : null,
        ),
        for (final sub in const <TimelineSubdivision>[
          TimelineSubdivision.fourBars,
          TimelineSubdivision.twoBars,
          TimelineSubdivision.oneBar,
          TimelineSubdivision.oneBeat,
          TimelineSubdivision.oneEighth,
          TimelineSubdivision.oneEighthTriplet,
          TimelineSubdivision.oneQuarter,
          TimelineSubdivision.oneSixteenthTriplet,
          TimelineSubdivision.oneThirtySecond,
          TimelineSubdivision.oneSixtyFourth,
        ])
          _rulerPopupItem(
            sub.keySuffix,
            mark(curOverride == sub, 'Grid: ${sub.label}'),
            st,
            textColor: curOverride == sub ? cyan : null,
          ),
        _rulerPopupItem(
          'toggle_triplet',
          mark(
            tripletOn,
            'Triplet Grid (${KeymapController.formatDisplayChord('Meta+Digit3')})',
          ),
          st,
          textColor: tripletOn ? cyan : null,
        ),
        _rulerPopupItem(
          'toggle_snap',
          mark(
            snapOn,
            'Magnetic Snap (${KeymapController.formatDisplayChord('Meta+Digit4')})',
          ),
          st,
          textColor: snapOn ? cyan : null,
        ),
      ],
    );
    if (!ctx.mounted || action == null) return;
    if (action == 'add_meter') {
      await _showRulerMidSongMeterDialog(ctx, clickedBar, st);
      return;
    }
    if (action == 'delete_meter') {
      widget.controller.deleteSongMeterChange(clickedBar);
      return;
    }
    if (action == 'adaptive') {
      widget.controller.arranger.setGridSubdivisionOverride(null);
      return;
    }
    if (action == 'toggle_triplet') {
      widget.controller.toggleTripletGridMode();
      widget.controller.arranger.setTripletGridEnabled(
        widget.controller.tripletGridEnabled,
      );
      return;
    }
    if (action == 'toggle_snap') {
      widget.controller.toggleMagneticSnapMode();
      return;
    }
    final chosen = switch (action) {
      '4_bars' => TimelineSubdivision.fourBars,
      '2_bars' => TimelineSubdivision.twoBars,
      '1_bar' => TimelineSubdivision.oneBar,
      '1_beat' => TimelineSubdivision.oneBeat,
      '1_8' => TimelineSubdivision.oneEighth,
      '1_8t' => TimelineSubdivision.oneEighthTriplet,
      '1_4' => TimelineSubdivision.oneQuarter,
      '1_16t' => TimelineSubdivision.oneSixteenthTriplet,
      '1_32' => TimelineSubdivision.oneThirtySecond,
      '1_64' => TimelineSubdivision.oneSixtyFourth,
      _ => null,
    };
    if (chosen != null) {
      if (chosen.isTriplet != widget.controller.tripletGridEnabled &&
          chosen.beats < 1.0) {
        widget.controller.toggleTripletGridMode();
      }
      widget.controller.arranger.setGridSubdivisionOverride(chosen);
    }
  }

  Future<void> _showRulerMidSongMeterDialog(
    BuildContext ctx,
    int bar,
    StudioThemeData st,
  ) async {
    const presets = <(int, int)>[
      (3, 4),
      (4, 4),
      (5, 4),
      (6, 8),
      (7, 8),
      (12, 8),
    ];
    final chosen = await showDialog<(int, int)>(
      context: ctx,
      builder:
          (BuildContext dialogCtx) => AlertDialog(
            key: const Key('timeline_mid_song_meter_dialog'),
            backgroundColor: st.surface,
            surfaceTintColor: Colors.transparent,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(10.0),
              side: BorderSide(color: st.divider, width: 0.8),
            ),
            title: Text(
              'Time Signature at Bar $bar',
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 12.0,
                fontWeight: FontWeight.w700,
                color: st.primaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
            content: Wrap(
              spacing: 6.0,
              runSpacing: 6.0,
              children: <Widget>[
                for (final (int n, int d) in presets)
                  InkWell(
                    key: Key('meter_preset_${n}_$d'),
                    onTap: () => Navigator.of(dialogCtx).pop((n, d)),
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 10.0,
                        vertical: 6.0,
                      ),
                      decoration: BoxDecoration(
                        color: st.interactiveSurface,
                        borderRadius: BorderRadius.circular(5.0),
                        border: Border.all(color: st.divider, width: 0.8),
                      ),
                      child: Text(
                        '$n/$d',
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 11.0,
                          fontWeight: FontWeight.w700,
                          color: st.primaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ),
                  ),
              ],
            ),
            actions: <Widget>[
              TextButton(
                onPressed: () => Navigator.of(dialogCtx).pop(),
                style: TextButton.styleFrom(
                  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  visualDensity: VisualDensity.compact,
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(5.0),
                    side: BorderSide(color: st.divider, width: 0.8),
                  ),
                ),
                child: Text(
                  'Cancel',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 11.0,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: st.secondaryText,
                  ),
                ),
              ),
            ],
          ),
    );
    if (chosen != null) {
      widget.controller.upsertSongMeterChange(
        bar: bar,
        numerator: chosen.$1,
        denominator: chosen.$2,
      );
    }
  }
}
