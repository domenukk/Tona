part of 'export_studio_modal.dart';

extension _ExportStudioModalSectionsExt on _ExportStudioModalState {
  Widget _buildCleanExportBody({
    required StudioThemeData theme,
    required Color accent,
    required double targetFloor,
    required String durationText,
    required List<SectionLens> sections,
  }) {
    final cleanSectionNames = <String>[
      for (final sec in sections) sec.name.replaceFirst('#', '').trim(),
    ].where((String s) => s.isNotEmpty).toList(growable: false);
    final useSectionDropdown = cleanSectionNames.length > 3;
    final activeSceneLabel = _videoPreset?.label ?? 'From Script';
    final isLight =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final dropdownBg = theme.interactiveSurface.withValues(
      alpha: isLight ? 0.55 : 0.42,
    );

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        _buildExportFormatsGrid(
          theme: theme,
          targetFloor: targetFloor,
          durationText: durationText,
        ),
        const SizedBox(height: 10.0),
        _buildSettingRow(
          label: 'Scope',
          theme: theme,
          children: <Widget>[
            _buildOptionPill(
              key: const Key('export_studio_scope_full'),
              label: 'Full Song',
              selected: _scopeKind == StudioExportScopeKind.fullSong,
              theme: theme,
              accent: accent,
              minHeight: targetFloor,
              onTap:
                  () => _updateExportState(() {
                    _scopeKind = StudioExportScopeKind.fullSong;
                    _selectedSectionName = null;
                  }),
            ),
            _buildOptionPill(
              key: const Key('export_studio_scope_loop'),
              label: 'Loop',
              selected: _scopeKind == StudioExportScopeKind.activeLoop,
              theme: theme,
              accent: accent,
              minHeight: targetFloor,
              onTap:
                  () => _updateExportState(() {
                    _scopeKind = StudioExportScopeKind.activeLoop;
                    _selectedSectionName = null;
                  }),
            ),
            if (useSectionDropdown)
              PopupMenuButton<String>(
                key: const Key('export_studio_scope_section_dropdown'),
                padding: EdgeInsets.zero,
                color: theme.card,
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(6.0),
                  side: BorderSide(color: theme.divider, width: 0.8),
                ),
                onSelected:
                    (String clean) => _updateExportState(() {
                      _scopeKind = StudioExportScopeKind.section;
                      _selectedSectionName = clean;
                    }),
                itemBuilder:
                    (BuildContext _) => <PopupMenuEntry<String>>[
                      for (final clean in cleanSectionNames)
                        PopupMenuItem<String>(
                          key: Key('export_studio_scope_section_$clean'),
                          value: clean,
                          height: 32.0,
                          child: Text(
                            '#$clean',
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 11.0,
                              fontWeight:
                                  _scopeKind == StudioExportScopeKind.section &&
                                          _selectedSectionName == clean
                                      ? FontWeight.w700
                                      : FontWeight.w500,
                              color:
                                  _scopeKind == StudioExportScopeKind.section &&
                                          _selectedSectionName == clean
                                      ? accent
                                      : theme.primaryText,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                        ),
                    ],
                child: Container(
                  constraints: BoxConstraints(minHeight: targetFloor),
                  padding: const EdgeInsets.symmetric(
                    horizontal: 9.0,
                    vertical: 4.0,
                  ),
                  decoration: BoxDecoration(
                    color:
                        _scopeKind == StudioExportScopeKind.section
                            ? accent.withValues(alpha: isLight ? 0.18 : 0.24)
                            : dropdownBg,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Text(
                        _scopeKind == StudioExportScopeKind.section &&
                                _selectedSectionName != null
                            ? '#$_selectedSectionName'
                            : 'Section (${cleanSectionNames.length})',
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.0,
                          height: 1.0,
                          fontWeight:
                              _scopeKind == StudioExportScopeKind.section
                                  ? FontWeight.w700
                                  : FontWeight.w500,
                          color:
                              _scopeKind == StudioExportScopeKind.section
                                  ? accent
                                  : theme.secondaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                      const SizedBox(width: 4.0),
                      TonaSvgIcon(
                        TonaIcon.chevronDown,
                        size: 11.0,
                        color:
                            _scopeKind == StudioExportScopeKind.section
                                ? accent
                                : theme.secondaryText,
                        excludeSemantics: true,
                      ),
                    ],
                  ),
                ),
              )
            else
              for (final clean in cleanSectionNames)
                _buildOptionPill(
                  key: Key('export_studio_scope_section_$clean'),
                  label: '#$clean',
                  selected:
                      _scopeKind == StudioExportScopeKind.section &&
                      _selectedSectionName == clean,
                  theme: theme,
                  accent: accent,
                  minHeight: targetFloor,
                  onTap:
                      () => _updateExportState(() {
                        _scopeKind = StudioExportScopeKind.section;
                        _selectedSectionName = clean;
                      }),
                ),
          ],
        ),
        const SizedBox(height: 8.0),
        _buildSettingRow(
          label: 'Audio',
          theme: theme,
          children: <Widget>[
            for (final sr in kStudioExportSampleRatesHz)
              _buildOptionPill(
                key: Key('export_studio_sr_$sr'),
                label: _formatExportSampleRate(sr),
                selected: _sampleRate == sr,
                theme: theme,
                accent: accent,
                minHeight: targetFloor,
                onTap: () => _updateExportState(() => _sampleRate = sr),
              ),
            for (final bits in kStudioExportBitDepths)
              _buildOptionPill(
                key: Key('export_studio_bits_$bits'),
                label: bits == 32 ? '32-bit Float' : '$bits-bit',
                selected: _bitDepth == bits,
                theme: theme,
                accent: accent,
                minHeight: targetFloor,
                onTap: () => _updateExportState(() => _bitDepth = bits),
              ),
            _buildOptionPill(
              key: const Key('export_studio_dither_toggle'),
              label: 'Dither',
              selected: _dither == StudioAudioDitherMode.tpdf16Bit,
              theme: theme,
              accent: accent,
              minHeight: targetFloor,
              onTap:
                  () => _updateExportState(
                    () =>
                        _dither =
                            _dither == StudioAudioDitherMode.tpdf16Bit
                                ? StudioAudioDitherMode.off
                                : StudioAudioDitherMode.tpdf16Bit,
                  ),
            ),
          ],
        ),
        const SizedBox(height: 8.0),
        _buildSettingRow(
          label: 'Normalize',
          theme: theme,
          children: <Widget>[
            for (final norm in StudioAudioNormalizationMode.values)
              _buildOptionPill(
                key: Key('export_studio_norm_${norm.wireSlug}'),
                label: norm.label,
                selected: _normalize == norm,
                theme: theme,
                accent: accent,
                minHeight: targetFloor,
                onTap: () => _updateExportState(() => _normalize = norm),
              ),
            _buildOptionPill(
              key: const Key('export_studio_stems_flac_toggle'),
              label:
                  _stemsFormat == StudioAudioExportFormat.flac
                      ? 'Stems: FLAC'
                      : 'Stems: WAV',
              selected: _stemsFormat == StudioAudioExportFormat.flac,
              theme: theme,
              accent: accent,
              minHeight: targetFloor,
              onTap:
                  () => _updateExportState(
                    () =>
                        _stemsFormat =
                            _stemsFormat == StudioAudioExportFormat.flac
                                ? StudioAudioExportFormat.wav
                                : StudioAudioExportFormat.flac,
                  ),
            ),
          ],
        ),
        const SizedBox(height: 10.0),
        Align(
          alignment: Alignment.centerLeft,
          child: TonaZeroLatencyTap(
            key: const Key('export_studio_toggle_video_options'),
            onTap:
                () => _updateExportState(
                  () => _showVideoOptions = !_showVideoOptions,
                ),
            borderRadius: BorderRadius.circular(5.0),
            child: Padding(
              padding: const EdgeInsets.symmetric(
                horizontal: 4.0,
                vertical: 4.0,
              ),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  TonaSvgIcon(
                    _showVideoOptions
                        ? TonaIcon.chevronDown
                        : TonaIcon.chevronRight,
                    size: 12.0,
                    color: theme.secondaryText,
                    excludeSemantics: true,
                  ),
                  const SizedBox(width: 4.0),
                  Flexible(
                    child: Text(
                      'Video & Visuals  ·  ${_aspectRatio.width}×${_aspectRatio.height} · $_videoFps FPS · $activeSceneLabel',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 10.0,
                        fontWeight: FontWeight.w600,
                        color: theme.secondaryText,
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
        ),
        if (_showVideoOptions) ...<Widget>[
          const SizedBox(height: 6.0),
          _buildSettingRow(
            label: 'Video',
            theme: theme,
            children: <Widget>[
              if (_isWeb)
                _buildOptionPill(
                  key: const Key('export_studio_video_fmt_webm'),
                  label: 'WebM (VP9)',
                  selected: true,
                  theme: theme,
                  accent: accent,
                  minHeight: targetFloor,
                  onTap:
                      () => _updateExportState(
                        () => _videoFormat = StudioVideoContainerFormat.webm,
                      ),
                )
              else
                for (final vf in StudioVideoContainerFormat.values)
                  _buildOptionPill(
                    key: Key('export_studio_video_fmt_${vf.wireSlug}'),
                    label: vf.label,
                    selected: _videoFormat == vf,
                    theme: theme,
                    accent: accent,
                    minHeight: targetFloor,
                    onTap: () => _updateExportState(() => _videoFormat = vf),
                  ),
              _buildOptionPill(
                key: const Key('export_studio_aspect_16_9'),
                label: '16:9',
                selected:
                    _aspectRatio == TonaVideoExportAspectRatio.landscape16x9,
                theme: theme,
                accent: accent,
                minHeight: targetFloor,
                onTap:
                    () => _updateExportState(
                      () =>
                          _aspectRatio =
                              TonaVideoExportAspectRatio.landscape16x9,
                    ),
              ),
              _buildOptionPill(
                key: const Key('export_studio_aspect_9_16'),
                label: '9:16',
                selected:
                    _aspectRatio == TonaVideoExportAspectRatio.vertical9x16,
                theme: theme,
                accent: accent,
                minHeight: targetFloor,
                onTap:
                    () => _updateExportState(
                      () =>
                          _aspectRatio =
                              TonaVideoExportAspectRatio.vertical9x16,
                    ),
              ),
              _buildOptionPill(
                key: const Key('export_studio_aspect_1_1'),
                label: '1:1',
                selected: _aspectRatio == TonaVideoExportAspectRatio.square1x1,
                theme: theme,
                accent: accent,
                minHeight: targetFloor,
                onTap:
                    () => _updateExportState(
                      () => _aspectRatio = TonaVideoExportAspectRatio.square1x1,
                    ),
              ),
              for (final fps in const <int>[30, 60])
                _buildOptionPill(
                  key: Key('export_studio_fps_$fps'),
                  label: '$fps FPS',
                  selected: _videoFps == fps,
                  theme: theme,
                  accent: accent,
                  minHeight: targetFloor,
                  onTap: () => _updateExportState(() => _videoFps = fps),
                ),
            ],
          ),
          const SizedBox(height: 6.0),
          _buildSceneStripRow(
            theme: theme,
            children: <Widget>[
              PopupMenuButton<String>(
                key: const Key('export_studio_scene_dropdown'),
                padding: EdgeInsets.zero,
                color: theme.card,
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(6.0),
                  side: BorderSide(color: theme.divider, width: 0.8),
                ),
                onSelected: (String value) {
                  _updateExportState(() {
                    if (value == '__from_script__') {
                      _videoPreset = null;
                    } else {
                      _videoPreset =
                          TonaVideoScenePreset.values
                              .where((TonaVideoScenePreset s) => s.id == value)
                              .firstOrNull;
                    }
                  });
                },
                itemBuilder:
                    (BuildContext _) => <PopupMenuEntry<String>>[
                      PopupMenuItem<String>(
                        key: const Key('export_studio_scene_from_script'),
                        value: '__from_script__',
                        height: 32.0,
                        child: Text(
                          'From Script',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 11.0,
                            fontWeight:
                                _videoPreset == null
                                    ? FontWeight.w700
                                    : FontWeight.w500,
                            color:
                                _videoPreset == null
                                    ? accent
                                    : theme.primaryText,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                      for (final scene in TonaVideoScenePreset.values)
                        PopupMenuItem<String>(
                          key: Key('export_studio_scene_${scene.id}'),
                          value: scene.id,
                          height: 32.0,
                          child: Text(
                            scene.label,
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 11.0,
                              fontWeight:
                                  _videoPreset == scene
                                      ? FontWeight.w700
                                      : FontWeight.w500,
                              color:
                                  _videoPreset == scene
                                      ? accent
                                      : theme.primaryText,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                        ),
                    ],
                child: Container(
                  constraints: BoxConstraints(minHeight: targetFloor),
                  padding: const EdgeInsets.symmetric(
                    horizontal: 10.0,
                    vertical: 5.0,
                  ),
                  decoration: BoxDecoration(
                    color: dropdownBg,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Text(
                        activeSceneLabel,
                        style: TextStyle(
                          fontFamily: AppConstants.monoFontFamily,
                          fontSize: 10.5,
                          height: 1.0,
                          fontWeight: FontWeight.w600,
                          color: theme.primaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                      const SizedBox(width: 6.0),
                      TonaSvgIcon(
                        TonaIcon.chevronDown,
                        size: 11.0,
                        color: theme.secondaryText,
                        excludeSemantics: true,
                      ),
                    ],
                  ),
                ),
              ),
            ],
          ),
        ],
      ],
    );
  }

  Widget _buildImportAndFilesBody({
    required StudioThemeData theme,
    required Color accent,
    required double targetFloor,
  }) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        _buildSettingRow(
          label: 'MIDI Mode',
          theme: theme,
          children: <Widget>[
            _buildOptionPill(
              key: const Key('export_studio_midi_mode_append'),
              label: 'Append Tracks',
              selected: _midiImportMode == StudioMidiImportMode.appendTracks,
              theme: theme,
              accent: accent,
              minHeight: targetFloor,
              onTap:
                  () => _updateExportState(
                    () => _midiImportMode = StudioMidiImportMode.appendTracks,
                  ),
            ),
            _buildOptionPill(
              key: const Key('export_studio_midi_mode_new'),
              label: 'New Song',
              selected: _midiImportMode == StudioMidiImportMode.newProject,
              theme: theme,
              accent: accent,
              minHeight: targetFloor,
              onTap:
                  () => _updateExportState(
                    () => _midiImportMode = StudioMidiImportMode.newProject,
                  ),
            ),
          ],
        ),
        const SizedBox(height: 10.0),
        _buildSettingRow(
          label: 'Import',
          theme: theme,
          children: <Widget>[
            _buildImportChip(
              key: const Key('export_studio_import_midi_btn'),
              icon: TonaIcon.piano,
              label:
                  _midiImportMode == StudioMidiImportMode.appendTracks
                      ? 'MIDI (Append)'
                      : 'MIDI (New)',
              theme: theme,
              minHeight: targetFloor,
              onTap: _importMidi,
            ),
            _buildImportChip(
              key: const Key('export_studio_import_als_btn'),
              icon: TonaIcon.layers,
              label: 'ALS Project (.als)',
              theme: theme,
              minHeight: targetFloor,
              onTap: _importAls,
            ),
            _buildImportChip(
              key: const Key('export_studio_import_tona_btn'),
              icon: TonaIcon.archive,
              label: 'Bundle (.tona)',
              theme: theme,
              minHeight: targetFloor,
              onTap: _importTonaBundle,
            ),
            _buildImportChip(
              key: const Key('export_studio_import_tree_zip_btn'),
              icon: TonaIcon.folderPresets,
              label: 'Tree (.zip)',
              theme: theme,
              minHeight: targetFloor,
              onTap: _importProjectTreeZip,
            ),
            _buildImportChip(
              key: const Key('export_studio_import_vs_btn'),
              icon: TonaIcon.code,
              label: 'Script (.tona)',
              theme: theme,
              minHeight: targetFloor,
              onTap: _importVsScript,
            ),
          ],
        ),
        const SizedBox(height: 10.0),
        _buildSettingRow(
          label: 'Source Tree',
          theme: theme,
          children: <Widget>[
            _buildImportChip(
              key: const Key('export_studio_project_tree_zip_btn'),
              icon: TonaIcon.download,
              label: 'Export Tree (.zip)',
              theme: theme,
              minHeight: targetFloor,
              onTap: _exportProjectTreeZip,
            ),
            _buildImportChip(
              key: const Key('export_studio_inspect_tree_btn'),
              icon: TonaIcon.folderPresets,
              label: 'Inspect Files',
              theme: theme,
              minHeight: targetFloor,
              onTap: _inspectProjectTree,
            ),
          ],
        ),
      ],
    );
  }
}
