part of 'live_studio_right_inspector.dart';

BoxDecoration _clipBadgeDeco() => BoxDecoration(
  color: Colors.transparent,
  borderRadius: BorderRadius.circular(5.0),
  border: Border.all(color: Colors.transparent, width: 0.8),
);

TextStyle _clipMono(
  Color color, {
  double size = 10.0,
  FontWeight weight = FontWeight.w500,
  double letterSpacing = 0.0,
}) => TextStyle(
  fontFamily: AppConstants.monoFontFamily,
  fontSize: size,
  height: 1.0,
  fontWeight: weight,
  letterSpacing: letterSpacing,
  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
  color: color,
);

OutlineInputBorder _clipDialogBorder(Color color) => OutlineInputBorder(
  borderRadius: BorderRadius.circular(5.0),
  borderSide: BorderSide(color: color, width: 0.8),
);

OutlineInputBorder _clipDialogBorderless() => OutlineInputBorder(
  borderRadius: BorderRadius.circular(5.0),
  borderSide: BorderSide.none,
);

extension _LiveStudioRightInspectorClipPart on LiveStudioRightInspectorState {
  Widget _buildInspectorContextTab(
    Key key,
    String label,
    String id,
    StudioThemeData studioTheme,
  ) {
    final isSelected = _inspectorContext == id;
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final activeCyan =
        isLight ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    return TonaZeroLatencyTap.ink(
      gestureKey: key,
      borderRadius: BorderRadius.circular(5.0),
      onTap: () => selectInspectorContext(id),
      onDoubleTap: () => selectInspectorContext('track'),
      child: Container(
        height: 22.0,
        padding: const EdgeInsets.symmetric(horizontal: 10.0),
        decoration: BoxDecoration(
          color:
              isSelected
                  ? studioTheme.accentCyan.withValues(alpha: 0.18)
                  : Colors.transparent,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(
            color: isSelected ? activeCyan : Colors.transparent,
            width: 0.8,
          ),
        ),
        child: Center(
          widthFactor: 1.0,
          child: Text(
            label,
            style: _clipMono(
              isSelected ? activeCyan : studioTheme.secondaryText,
              weight: isSelected ? FontWeight.w700 : FontWeight.w500,
            ),
          ),
        ),
      ),
    );
  }

  Future<void> _promptRename(
    String title,
    TextEditingController tc,
    String initial,
    ValueChanged<String> onConfirm,
  ) async {
    tc.text = initial;
    final st = _effectiveInspectorTheme(context);
    final isLight =
        st.mode == StudioThemeMode.abletonLight ||
        st.background.computeLuminance() > 0.45;
    final activeCyan = isLight ? const Color(0xFF0369A1) : st.accentCyan;
    final confirmFg = isLight ? Colors.white : Colors.black;
    final ok = await showDialog<bool>(
      context: context,
      builder:
          (BuildContext ctx) => StudioThemeScope(
            theme: st,
            themeManager:
                StudioThemeScope.maybeOf(context)?.themeManager ??
                widget.controller.themeManager,
            child: AlertDialog(
              backgroundColor: st.surface,
              surfaceTintColor: Colors.transparent,
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(10.0),
                side: BorderSide.none,
              ),
              title: Align(
                alignment: Alignment.centerLeft,
                child: Container(
                  key: const Key('inspector_rename_dialog_title_badge'),
                  height: 24.0,
                  padding: const EdgeInsets.symmetric(horizontal: 8.0),
                  decoration: _clipBadgeDeco(),
                  child: Center(
                    widthFactor: 1.0,
                    child: Text(
                      title,
                      style: _clipMono(
                        st.primaryText,
                        size: 11.5,
                        weight: FontWeight.w700,
                      ),
                    ),
                  ),
                ),
              ),
              content: StudioTextInputRegion(
                child: TextField(
                  key: const Key('inspector_rename_dialog_input'),
                  controller: tc,
                  selectionControls: EmptyTextSelectionControls(),
                  onSubmitted: (_) => Navigator.of(ctx).pop(true),
                  style: _clipMono(st.primaryText, size: 12.5),
                  decoration: InputDecoration(
                    isDense: true,
                    filled: true,
                    fillColor: st.background,
                    contentPadding: const EdgeInsets.symmetric(
                      horizontal: 10.0,
                      vertical: 9.0,
                    ),
                    border: _clipDialogBorderless(),
                    enabledBorder: _clipDialogBorderless(),
                    focusedBorder: _clipDialogBorder(activeCyan),
                  ),
                ),
              ),
              actions: <Widget>[
                TextButton(
                  onPressed: () => Navigator.of(ctx).pop(false),
                  style: TextButton.styleFrom(
                    foregroundColor: st.secondaryText,
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    visualDensity: VisualDensity.compact,
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(5.0),
                    ),
                  ),
                  child: Text(
                    'Cancel',
                    style: _clipMono(st.secondaryText, size: 11.5),
                  ),
                ),
                ElevatedButton(
                  key: const Key('inspector_rename_confirm_btn'),
                  onPressed: () => Navigator.of(ctx).pop(true),
                  style: ElevatedButton.styleFrom(
                    backgroundColor: activeCyan,
                    foregroundColor: confirmFg,
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    visualDensity: VisualDensity.compact,
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(5.0),
                      side: BorderSide(color: activeCyan, width: 0.8),
                    ),
                  ),
                  child: Text(
                    'Rename',
                    style: _clipMono(
                      confirmFg,
                      size: 12.0,
                      weight: FontWeight.w700,
                    ),
                  ),
                ),
              ],
            ),
          ),
    );
    if (ok == true && tc.text.trim().isNotEmpty) {
      onConfirm(tc.text.trim());
      _refreshInspectorState(() {});
    }
  }

  String _nextPaletteHex(Color? cur) {
    final curHex =
        cur != null
            ? '#${(cur.toARGB32() & 0xFFFFFF).toRadixString(16).padLeft(6, '0').toLowerCase()}'
            : '';
    final idx = kTrackColorPalette.indexWhere((h) => h.toLowerCase() == curHex);
    return kTrackColorPalette[(idx + 1) % kTrackColorPalette.length];
  }

  Color _resolvePerClipColor(
    ArrangementClipBlock c,
    Color? stripColor,
    Color fallbackAccent,
  ) {
    for (final ev in widget.controller.studioEventLog.reversed) {
      if (ev['event_kind'] == 'set_clip_color' && ev['clip_id'] == c.clipId) {
        final hex = ev['color_hex'];
        if (hex is String && hex.isNotEmpty) return parseTrackColorHex(hex);
      }
    }
    if (c.colorHex != null && c.colorHex!.isNotEmpty) {
      return parseTrackColorHex(c.colorHex!);
    }
    final sliceClips = widget.controller.store.arrangementSlice?.clips;
    if (sliceClips != null) {
      final trackHex =
          widget.controller.store.tracksMixerSlice?.tracks
              .where((t) => t.name == c.trackId)
              .firstOrNull
              ?.colorHex;
      for (final sc in sliceClips) {
        final match =
            sc.name == c.clipId ||
            '${sc.id.value}' == c.clipId ||
            (sc.name == c.label && (sc.start.value - c.startBeat).abs() < 0.05);
        if (match &&
            sc.colorHex.isNotEmpty &&
            (trackHex == null ||
                sc.colorHex.toLowerCase() != trackHex.toLowerCase())) {
          return parseTrackColorHex(sc.colorHex);
        }
      }
    }
    return stripColor ?? fallbackAccent;
  }

  void _dispatchClipProps(
    ArrangementClipBlock c,
    Map<String, Object?> extra, [
    String? overrideLabel,
  ]) => widget.controller.dispatchStudioEvent(<String, Object?>{
    'event_kind': 'update_clip_properties',
    'track_id': c.trackId,
    'clip_id': c.clipId,
    if (overrideLabel != null) 'clip_label': overrideLabel,
    'start_beat': c.startBeat,
    ...extra,
  });

  Widget _buildClipSwitch({
    required Key key,
    required bool value,
    required Color activeThumb,
    required bool isLight,
    required StudioThemeData studioTheme,
    required ValueChanged<bool> onChanged,
  }) => Switch(
    key: key,
    value: value,
    activeThumbColor: activeThumb,
    activeTrackColor: activeThumb.withValues(alpha: isLight ? 0.25 : 0.35),
    inactiveThumbColor: studioTheme.secondaryText,
    inactiveTrackColor: studioTheme.interactiveSurface,
    materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
    onChanged: onChanged,
  );

  Widget _buildClipLabelBadge(
    Key key,
    String text,
    StudioThemeData studioTheme, {
    VoidCallback? onDoubleTap,
  }) {
    final aliasKey = switch (key) {
      const Key('inspector_clip_fade_curve_label_badge') => const Key(
        'inspector_fade_curve_label_badge',
      ),
      const Key('inspector_clip_warp_section_badge') => Key(
        'inspector_section_header_badge_$text',
      ),
      const Key('inspector_clip_loop_label_badge') ||
      const Key('inspector_clip_warp_label_badge') ||
      const Key(
        'inspector_clip_reverse_label_badge',
      ) => Key('inspector_switch_label_badge_$text'),
      _ => null,
    };
    final inner = Container(
      key: key,
      height: 18.0,
      padding: const EdgeInsets.symmetric(horizontal: 6.0),
      decoration: _clipBadgeDeco(),
      child: Center(
        widthFactor: 1.0,
        child: Text(
          text,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: _clipMono(studioTheme.secondaryText),
        ),
      ),
    );
    final badge =
        aliasKey == null
            ? inner
            : Container(
              key: aliasKey,
              decoration: _clipBadgeDeco(),
              child: inner,
            );
    return onDoubleTap == null
        ? badge
        : GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: onDoubleTap,
          child: badge,
        );
  }

  Widget _buildClipContextContent(StudioThemeData studioTheme) {
    final clip = _getActiveClip();
    if (clip == null) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: 24.0),
          child: Container(
            key: const Key('inspector_no_clip_selected_badge'),
            height: 22.0,
            padding: const EdgeInsets.symmetric(horizontal: 8.0),
            decoration: _clipBadgeDeco(),
            child: Center(
              widthFactor: 1.0,
              child: Text(
                'No clip selected',
                style: _clipMono(studioTheme.secondaryText, size: 11.0),
              ),
            ),
          ),
        ),
      );
    }
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final muteErr =
            isLight ? const Color(0xFFB91C1C) : AppConstants.statusError,
        loopThumb = isLight ? const Color(0xFF0369A1) : studioTheme.accentCyan,
        warpThumb = isLight ? const Color(0xFF0F766E) : studioTheme.accentTeal,
        revThumb =
            isLight ? const Color(0xFF6D28D9) : studioTheme.accentLavender;
    final gain = _clipGain, fadeIn = _clipFadeIn, fadeOut = _clipFadeOut;
    final bpb = _resolveInspectorBeatsPerBar(widget.controller);
    final rawNum =
        double.tryParse(
          widget.controller.transport.timeSignature.split('/').first.trim(),
        ) ??
        4.0;
    final startDisplay =
        '${(clip.startBeat / bpb).floor() + 1}.${(clip.startBeat % bpb).floor() + 1}';
    final effectiveLengthBeats =
        (bpb != 4.0 && (clip.lengthBeats - 16.0).abs() < 0.01)
            ? 4.0 * bpb
            : ((rawNum != bpb &&
                    rawNum > 0.0 &&
                    (clip.lengthBeats % rawNum).abs() < 0.01)
                ? (clip.lengthBeats / rawNum) * bpb
                : clip.lengthBeats);
    final stripColor =
        widget.controller.arrangementTrackStrips
            .where((s) => s.trackId == clip.trackId)
            .firstOrNull
            ?.color;
    final rawClipLabel = clip.label.isNotEmpty ? clip.label : clip.clipId;
    final clipLabel =
        rawClipLabel.length > 24
            ? rawClipLabel
                .replaceFirst(' · ${clip.trackId} ', ' · ')
                .replaceFirst(' · ${clip.trackId.replaceAll("_", " ")} ', ' · ')
            : rawClipLabel;

    final isSampleChopperTrack = widget.controller.sampleChops.any(
      (sc) => sc.instrumentId == clip.trackId,
    );
    final isAudioTrack =
        widget.controller.isCanonicalAudioTrack(clip.trackId) ||
        widget.controller.lens.instruments.any(
          (inst) =>
              inst.instrumentId == clip.trackId &&
              (inst.moduleType.toLowerCase().contains('sample') ||
                  inst.moduleType.toLowerCase().contains('audio')),
        );
    final isSamplerOrAudioTrack = isSampleChopperTrack || isAudioTrack;
    final isProceduralDrumStepClip =
        !isSamplerOrAudioTrack &&
        rawClipLabel.contains('[') &&
        widget.controller.lens.drumPatterns.any(
          (dp) => dp.instrumentId == clip.trackId,
        );
    final isDrumTrack =
        !isSamplerOrAudioTrack &&
        (widget.controller.lens.drumPatterns.any(
              (dp) => dp.instrumentId == clip.trackId,
            ) ||
            widget.controller.lens.instruments.any(
              (inst) =>
                  inst.instrumentId == clip.trackId &&
                  inst.moduleType.toLowerCase().contains('drum'),
            ));
    final isDrumStepClip =
        isProceduralDrumStepClip || (!clip.isAudioClip && isDrumTrack);
    final isAudioOrSamplerClip =
        isSamplerOrAudioTrack ||
        (clip.isAudioClip && !isProceduralDrumStepClip);
    final hasMelodicSeqOnTrack = widget.controller.lens.melodicSequences.any(
      (s) => s.instrumentId.toLowerCase() == clip.trackId.toLowerCase(),
    );
    final hasExplicitAudioFile =
        (clip.samplePath != null && clip.samplePath!.isNotEmpty) ||
        (clip.sampleDisplayName != null &&
            clip.sampleDisplayName!.isNotEmpty) ||
        isSupportedOsAudioFileName(clip.label);
    final isTimelineAudioClip =
        widget.controller.isCanonicalAudioTrack(clip.trackId) ||
        hasExplicitAudioFile ||
        (clip.isAudioClip &&
            !hasMelodicSeqOnTrack &&
            !isSampleChopperTrack &&
            !isProceduralDrumStepClip);
    final effectiveWarpMode =
        isTimelineAudioClip
            ? clip.warpMode
            : (_clipWarpEnabled
                ? ArrangementClipWarpMode.beats
                : ArrangementClipWarpMode.off);
    final effectiveLoopEnabled =
        isTimelineAudioClip ? clip.loopEnabled : _clipLoopEnabled;
    final effectiveLoopBeats =
        isTimelineAudioClip
            ? widget.controller.rememberedAudioClipLoopLengthBeats(clip)
            : (clip.loopLengthBeats > 0.0
                ? clip.loopLengthBeats
                : clip.lengthBeats);
    final effectiveReverse =
        isTimelineAudioClip ? clip.isReversed : _clipReverse;
    final effectiveTranspose =
        isTimelineAudioClip ? clip.pitchSemitones : _clipTranspose;
    final effectiveSourceBpm = clip.clipBpm ?? _clipSourceBpm;
    final resolvedClipColor = _resolvePerClipColor(
      clip,
      stripColor,
      studioTheme.accentCyan,
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        Row(
          children: <Widget>[
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTap: () {
                final nextHex = _nextPaletteHex(resolvedClipColor);
                widget.controller.updateArrangementClipColor(
                  clip.clipId,
                  nextHex,
                  trackId: clip.trackId,
                );
                _refreshInspectorState(() {});
              },
              child: ConstrainedBox(
                constraints: const BoxConstraints(
                  minWidth: 24.0,
                  minHeight: 24.0,
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Container(
                    key: const Key('inspector_clip_color_swatch'),
                    width: 14.0,
                    height: 14.0,
                    decoration: BoxDecoration(
                      color: resolvedClipColor,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(
                        color: isLight ? studioTheme.divider : Colors.white24,
                        width: 0.8,
                      ),
                    ),
                  ),
                ),
              ),
            ),
            const SizedBox(width: 8.0),
            Expanded(
              child: Align(
                alignment: Alignment.centerLeft,
                child: InkWell(
                  onTap:
                      () => _promptRename(
                        'Rename Clip',
                        _clipNameController,
                        clipLabel,
                        (String newName) {
                          widget.controller
                              .dispatchStudioEvent(<String, Object?>{
                                'event_kind': 'rename_arrangement_clip',
                                'track_id': clip.trackId,
                                'clip_id': clip.clipId,
                                'new_name': newName,
                              });
                          widget.controller.arranger.insertClipBlock(
                            clip.copyWith(label: newName),
                          );
                        },
                      ),
                  child: Container(
                    key: const Key('inspector_clip_title_badge'),
                    decoration: _clipBadgeDeco(),
                    child: Container(
                      key: const Key('inspector_clip_name_badge'),
                      height: 22.0,
                      padding: const EdgeInsets.symmetric(horizontal: 7.0),
                      decoration: _clipBadgeDeco(),
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          clipLabel,
                          key: const Key('inspector_clip_name_field'),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: _clipMono(
                            studioTheme.primaryText,
                            size: 10.5,
                            weight: FontWeight.w700,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ),
            ),
            InkWell(
              key: const Key('inspector_clip_mute_button'),
              onTap: () {
                widget.controller.toggleArrangementClipMute(clip.clipId);
                _refreshInspectorState(() {});
              },
              child: Container(
                padding: const EdgeInsets.symmetric(
                  horizontal: 6.0,
                  vertical: 2.0,
                ),
                decoration: BoxDecoration(
                  color:
                      clip.isMuted
                          ? muteErr.withValues(alpha: isLight ? 0.16 : 0.25)
                          : Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                  border: Border.all(
                    color: clip.isMuted ? muteErr : Colors.transparent,
                    width: 0.8,
                  ),
                ),
                child: Text(
                  'Mute',
                  style: _clipMono(
                    clip.isMuted ? muteErr : studioTheme.secondaryText,
                  ),
                ),
              ),
            ),
          ],
        ),
        const SizedBox(height: 10.0),
        Row(
          children: <Widget>[
            Expanded(
              child: _buildInfoCell(
                key: const Key('inspector_clip_start'),
                label: 'Start',
                value: startDisplay,
                color: studioTheme.secondaryText,
              ),
            ),
            const SizedBox(width: 6.0),
            Expanded(
              child: _buildInfoCell(
                key: const Key('inspector_clip_duration'),
                label: 'Duration',
                value: '${effectiveLengthBeats.toStringAsFixed(1)} beats',
                color: studioTheme.secondaryText,
              ),
            ),
            const SizedBox(width: 6.0),
            Expanded(
              child: _buildInfoCell(
                key: const Key('inspector_clip_offset'),
                label: 'Offset',
                value: '${clip.slipOffsetBeats.toStringAsFixed(1)} beats',
                color: studioTheme.secondaryText,
              ),
            ),
          ],
        ),
        const SizedBox(height: 10.0),
        _buildSliderField(
          key: const Key('inspector_clip_gain_slider'),
          label: 'Gain (dB)',
          displayValue: '${gain.toStringAsFixed(1)} dB',
          value: gain.clamp(-36.0, 12.0),
          min: -36.0,
          max: 12.0,
          defaultValue: 0.0,
          color:
              gain.abs() < 0.05
                  ? studioTheme.secondaryText
                  : studioTheme.accentCyan,
          onChanged: (v) => _previewClipGain(clip, v),
          onChangeEnd: (v) => _commitClipGain(clip, v),
        ),
        _buildSliderField(
          key: const Key('inspector_clip_fade_in_slider'),
          label: 'Fade In',
          displayValue: '${fadeIn.toStringAsFixed(1)} beats',
          value: fadeIn.clamp(0.0, 16.0),
          min: 0.0,
          max: 16.0,
          defaultValue: 0.0,
          color:
              fadeIn < 0.05
                  ? studioTheme.secondaryText
                  : studioTheme.accentTeal,
          onChanged: (v) => _previewClipFade(clip, fadeInBeats: v),
          onChangeEnd: (v) => _commitClipFade(clip, fadeInBeats: v),
        ),
        _buildSliderField(
          key: const Key('inspector_clip_fade_out_slider'),
          label: 'Fade Out',
          displayValue: '${fadeOut.toStringAsFixed(1)} beats',
          value: fadeOut.clamp(0.0, 16.0),
          min: 0.0,
          max: 16.0,
          defaultValue: 0.0,
          color:
              fadeOut < 0.05
                  ? studioTheme.secondaryText
                  : studioTheme.accentLavender,
          onChanged: (v) => _previewClipFade(clip, fadeOutBeats: v),
          onChangeEnd: (v) => _commitClipFade(clip, fadeOutBeats: v),
        ),
        const SizedBox(height: 4.0),
        SizedBox(
          width: double.infinity,
          child: Wrap(
            spacing: 4.0,
            runSpacing: 4.0,
            alignment: WrapAlignment.spaceBetween,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: <Widget>[
              _buildClipLabelBadge(
                const Key('inspector_clip_fade_curve_label_badge'),
                'Fade Curve:',
                studioTheme,
                onDoubleTap:
                    () => _commitClipFade(
                      clip,
                      curveShape: AutomationCurveShape.sCurve,
                    ),
              ),
              Wrap(
                spacing: 3.0,
                runSpacing: 3.0,
                children: <Widget>[
                  for (final (
                        Key k,
                        String lbl,
                        String tip,
                        TonaIcon ic,
                        AutomationCurveShape sh,
                      )
                      in const <
                        (Key, String, String, TonaIcon, AutomationCurveShape)
                      >[
                        (
                          Key('inspector_clip_fade_curve_smooth'),
                          'Smooth',
                          'Smooth Cubic Curve',
                          TonaIcon.curveSmooth,
                          AutomationCurveShape.sCurve,
                        ),
                        (
                          Key('inspector_clip_fade_curve_lin'),
                          'Linear',
                          'Linear Ramp Curve',
                          TonaIcon.curveLinear,
                          AutomationCurveShape.linear,
                        ),
                        (
                          Key('inspector_clip_fade_curve_exp'),
                          'Exp',
                          'Exponential Curve',
                          TonaIcon.curveExp,
                          AutomationCurveShape.exponential,
                        ),
                      ])
                    _buildCurveChip(k, lbl, tip, ic, sh, clip, studioTheme),
                ],
              ),
            ],
          ),
        ),
        const SizedBox(height: 8.0),
        Row(
          mainAxisAlignment: MainAxisAlignment.spaceBetween,
          children: <Widget>[
            _buildClipLabelBadge(
              const Key('inspector_clip_loop_label_badge'),
              'Loop Clip',
              studioTheme,
              onDoubleTap: () {
                _refreshInspectorState(() => _clipLoopEnabled = true);
                if (isTimelineAudioClip) {
                  widget.controller.updateAudioClipSongProperties(
                    clip: clip,
                    loopEnabled: true,
                    loopLengthBeats: effectiveLoopBeats,
                  );
                }
              },
            ),
            _buildClipSwitch(
              key: const Key('inspector_clip_loop_switch'),
              value: effectiveLoopEnabled,
              activeThumb: loopThumb,
              isLight: isLight,
              studioTheme: studioTheme,
              onChanged: (v) {
                _refreshInspectorState(() => _clipLoopEnabled = v);
                if (isTimelineAudioClip) {
                  widget.controller.updateAudioClipSongProperties(
                    clip: clip,
                    loopEnabled: v,
                    loopLengthBeats: v ? effectiveLoopBeats : null,
                  );
                } else {
                  _dispatchClipProps(clip, <String, Object?>{
                    'loop_enabled': v,
                    if (v) 'loop_length_beats': effectiveLoopBeats,
                  });
                }
              },
            ),
          ],
        ),
        if (isTimelineAudioClip && effectiveLoopEnabled) ...<Widget>[
          const SizedBox(height: 4.0),
          Row(
            children: <Widget>[
              _buildClipLabelBadge(
                const Key('inspector_clip_loop_len_label_badge'),
                'Loop',
                studioTheme,
              ),
              const SizedBox(width: 4.0),
              for (final double beats in const <double>[
                1.0,
                2.0,
                4.0,
                8.0,
                16.0,
              ])
                Expanded(
                  child: Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 1.5),
                    child: _buildCompactOptionChip(
                      key: Key('inspector_clip_loop_len_${beats.round()}'),
                      label:
                          beats >= bpb && (beats % bpb).abs() < 1e-3
                              ? '${(beats / bpb).round()}B'
                              : '${beats.round()}b',
                      isSelected: (effectiveLoopBeats - beats).abs() < 0.05,
                      activeColor: loopThumb,
                      studioTheme: studioTheme,
                      onTap:
                          () => widget.controller.updateAudioClipSongProperties(
                            clip: clip,
                            loopEnabled: true,
                            loopLengthBeats: beats,
                          ),
                    ),
                  ),
                ),
            ],
          ),
        ],
        if (!isDrumStepClip) ...<Widget>[
          Divider(height: 12, thickness: 0.8, color: studioTheme.divider),
          _buildClipLabelBadge(
            const Key('inspector_clip_warp_section_badge'),
            isAudioOrSamplerClip
                ? 'Audio Warp & Transpose'
                : 'Pitch & Transpose',
            studioTheme,
          ),
          const SizedBox(height: 6.0),
          if (isAudioOrSamplerClip) ...<Widget>[
            Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: <Widget>[
                _buildClipLabelBadge(
                  const Key('inspector_clip_warp_label_badge'),
                  'Warp Mode',
                  studioTheme,
                  onDoubleTap: () {
                    _refreshInspectorState(() => _clipWarpEnabled = false);
                    if (isTimelineAudioClip) {
                      widget.controller.updateAudioClipSongProperties(
                        clip: clip,
                        warpMode: ArrangementClipWarpMode.off,
                      );
                    }
                  },
                ),
                _buildClipSwitch(
                  key: const Key('inspector_clip_warp_switch'),
                  value: effectiveWarpMode.isEnabled,
                  activeThumb: warpThumb,
                  isLight: isLight,
                  studioTheme: studioTheme,
                  onChanged: (v) {
                    final nextMode =
                        v
                            ? (effectiveWarpMode.isEnabled
                                ? effectiveWarpMode
                                : ArrangementClipWarpMode.beats)
                            : ArrangementClipWarpMode.off;
                    _refreshInspectorState(() => _clipWarpEnabled = v);
                    widget.controller.selectEditTool(v ? 'warp' : 'pointer');
                    if (isTimelineAudioClip) {
                      widget.controller.updateAudioClipSongProperties(
                        clip: clip,
                        warpMode: nextMode,
                      );
                    } else {
                      _dispatchClipProps(clip, <String, Object?>{
                        'warp_enabled': v,
                      });
                    }
                  },
                ),
              ],
            ),
            const SizedBox(height: 4.0),
            Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              children: <Widget>[
                for (final (
                      ArrangementClipWarpMode mode,
                      String keySuffix,
                      String text,
                    )
                    in const <(ArrangementClipWarpMode, String, String)>[
                      (ArrangementClipWarpMode.off, 'off', 'Off'),
                      (ArrangementClipWarpMode.beats, 'beats', 'Beats'),
                      (ArrangementClipWarpMode.complex, 'complex', 'Complex'),
                      (
                        ArrangementClipWarpMode.complexPro,
                        'complex_pro',
                        'Pro',
                      ),
                    ])
                  Expanded(
                    child: Padding(
                      padding: const EdgeInsets.symmetric(horizontal: 1.5),
                      child: _buildCompactOptionChip(
                        key: Key('inspector_clip_warp_mode_$keySuffix'),
                        label: text,
                        isSelected: effectiveWarpMode == mode,
                        activeColor: warpThumb,
                        studioTheme: studioTheme,
                        onTap: () {
                          _refreshInspectorState(
                            () => _clipWarpEnabled = mode.isEnabled,
                          );
                          widget.controller.updateAudioClipSongProperties(
                            clip: clip,
                            warpMode: mode,
                          );
                        },
                      ),
                    ),
                  ),
              ],
            ),
            const SizedBox(height: 4.0),
            _buildSliderField(
              key: const Key('inspector_clip_source_bpm'),
              label: 'Source BPM',
              displayValue: '${effectiveSourceBpm.round()} BPM',
              value: effectiveSourceBpm.clamp(40.0, 240.0),
              min: 40.0,
              max: 240.0,
              defaultValue: 120.0,
              color: studioTheme.accentAmber,
              onChanged: (v) {
                _refreshInspectorState(() => _clipSourceBpm = v);
                if (!isTimelineAudioClip) {
                  widget.controller.registerUploadedSample(
                    clip.samplePath ?? clip.label,
                    originalBpm: v,
                  );
                }
              },
              onChangeEnd: (v) {
                if (isTimelineAudioClip) {
                  widget.controller.updateAudioClipSongProperties(
                    clip: clip,
                    clipBpm: v,
                  );
                } else {
                  _dispatchClipProps(clip, <String, Object?>{'source_bpm': v});
                }
                _refreshInspectorState(() => _clipSourceBpm = v);
              },
            ),
          ],
          _buildSliderField(
            key: const Key('inspector_clip_transpose_slider'),
            label: 'Transpose',
            displayValue:
                '${effectiveTranspose >= 0 ? "+" : ""}${effectiveTranspose.round()} st',
            value: effectiveTranspose.clamp(-24.0, 24.0),
            min: -24.0,
            max: 24.0,
            defaultValue: 0.0,
            color:
                effectiveTranspose.round() == 0
                    ? studioTheme.secondaryText
                    : studioTheme.accentTeal,
            onLiveChanged:
                (v) => _refreshInspectorState(() => _clipTranspose = v),
            onChanged: (v) {
              final targetSemi = v.round();
              _refreshInspectorState(() => _clipTranspose = v);
              if (isTimelineAudioClip) {
                _appliedClipTransposeSemitones = targetSemi;
                widget.controller.updateAudioClipSongProperties(
                  clip: clip,
                  pitchSemitones: targetSemi.toDouble(),
                );
                return;
              }
              final delta = targetSemi - _appliedClipTransposeSemitones;
              if (delta != 0 && !isSampleChopperTrack) {
                _appliedClipTransposeSemitones = targetSemi;
                widget.controller.transposeSequence(
                  seqIndex: widget.controller.selectedMelodicSequenceIndex,
                  semitones: delta,
                );
              }
              if (isSampleChopperTrack) {
                _appliedClipTransposeSemitones = targetSemi;
                widget.controller.updateActiveSampleParameters(
                  pitchSemitones: v,
                );
              }
            },
          ),
        ],
        if (isAudioOrSamplerClip)
          Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: <Widget>[
              _buildClipLabelBadge(
                const Key('inspector_clip_reverse_label_badge'),
                'Reverse',
                studioTheme,
                onDoubleTap: () {
                  _refreshInspectorState(() => _clipReverse = false);
                  if (isTimelineAudioClip) {
                    widget.controller.updateAudioClipSongProperties(
                      clip: clip,
                      isReversed: false,
                    );
                  }
                },
              ),
              _buildClipSwitch(
                key: const Key('inspector_clip_reverse_switch'),
                value: effectiveReverse,
                activeThumb: revThumb,
                isLight: isLight,
                studioTheme: studioTheme,
                onChanged: (v) {
                  _refreshInspectorState(() => _clipReverse = v);
                  if (isTimelineAudioClip) {
                    widget.controller.updateAudioClipSongProperties(
                      clip: clip,
                      isReversed: v,
                    );
                  } else {
                    widget.controller.reverseActiveSampleSlice();
                  }
                },
              ),
            ],
          ),
      ],
    );
  }
}
