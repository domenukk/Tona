part of 'preferences_modal.dart';

extension _PreferencesModalCollabTabsExt on _PreferencesModalState {
  Widget _buildPrefChoiceChip({
    required Key key,
    required String label,
    required bool selected,
    required ValueChanged<bool> onSelected,
    VoidCallback? onDoubleTap,
  }) {
    final studioTheme = _studioTheme;
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    return ChoiceChip(
      key: key,
      label: Text(label),
      selected: selected,
      visualDensity: VisualDensity.compact,
      materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
      labelPadding: const EdgeInsets.symmetric(horizontal: 2.0),
      padding: const EdgeInsets.symmetric(horizontal: 4.0, vertical: 2.0),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(5.0)),
      selectedColor: _activeCyan.withValues(alpha: isLight ? 0.15 : 0.22),
      backgroundColor: studioTheme.card,
      checkmarkColor: _activeCyan,
      side:
          selected
              ? BorderSide(color: _activeCyan, width: 0.8)
              : BorderSide.none,
      labelStyle: TextStyle(
        fontFamily: AppConstants.monoFontFamily,
        fontSize: 11.0,
        fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
        color: selected ? _activeCyan : studioTheme.primaryText,
        fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
      ),
      onSelected:
          onDoubleTap == null
              ? onSelected
              : (bool val) =>
                  _bindTapWithDoubleTap(
                    'chip_$key',
                    onTap: () => onSelected(val),
                    onDoubleTap: onDoubleTap,
                  )(),
    );
  }

  Widget _buildExportElevatedBtn({
    required Key key,
    required TonaIcon icon,
    required String label,
    required VoidCallback? onPressed,
  }) {
    final studioTheme = _studioTheme;
    return ElevatedButton.icon(
      key: key,
      icon: TonaSvgIcon(icon, size: 13.0, color: studioTheme.primaryText),
      label: Text(
        label,
        style: TextStyle(
          fontSize: 11.0,
          height: 1.0,
          fontWeight: FontWeight.w600,
          color: studioTheme.primaryText,
          fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
        ),
      ),
      style: ElevatedButton.styleFrom(
        backgroundColor: studioTheme.card,
        foregroundColor: studioTheme.primaryText,
        minimumSize: const Size(0, 28.0),
        fixedSize: const Size.fromHeight(28.0),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        visualDensity: VisualDensity.compact,
        padding: const EdgeInsets.symmetric(horizontal: 7.0),
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(5.0),
          side: BorderSide.none,
        ),
      ),
      onPressed: onPressed,
    );
  }

  Widget _buildImportOutlinedBtn({
    required Key key,
    required TonaIcon icon,
    required String label,
    required VoidCallback? onPressed,
  }) {
    final studioTheme = _studioTheme;
    return OutlinedButton.icon(
      key: key,
      icon: TonaSvgIcon(icon, size: 13.0, color: studioTheme.secondaryText),
      label: Text(
        label,
        style: TextStyle(
          fontSize: 11.0,
          height: 1.0,
          color: studioTheme.primaryText,
          fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
        ),
      ),
      style: OutlinedButton.styleFrom(
        backgroundColor: studioTheme.card,
        foregroundColor: studioTheme.primaryText,
        side: BorderSide.none,
        minimumSize: const Size(0, 28.0),
        fixedSize: const Size.fromHeight(28.0),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        visualDensity: VisualDensity.compact,
        padding: const EdgeInsets.symmetric(horizontal: 7.0),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(5.0)),
      ),
      onPressed: onPressed,
    );
  }

  Widget _buildExportGroupLabel(
    String keyName,
    String label, {
    VoidCallback? onDoubleTap,
  }) {
    final badge = Container(
      key: Key(keyName),
      height: 22.0,
      padding: const EdgeInsets.symmetric(horizontal: 6.0),
      decoration: _kPrefTransparentBadgeDeco,
      child: Center(
        widthFactor: 1.0,
        child: Text(
          label,
          style: TextStyle(
            fontFamily: AppConstants.monoFontFamily,
            color: _studioTheme.secondaryText,
            fontSize: 11.0,
            height: 1.0,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          ),
        ),
      ),
    );
    if (onDoubleTap == null) return badge;
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onDoubleTap: onDoubleTap,
      child: badge,
    );
  }

  Widget _buildWorkspaceTab() {
    final ws = _prefs.workspace;
    final sections = widget.controller?.lens.sections ?? const [];
    final tracks = widget.controller?.getTrackIdentifiers() ?? const <String>[];
    final effectiveExportTrack =
        (_selectedExportTrack == 'all' || tracks.contains(_selectedExportTrack))
            ? _selectedExportTrack
            : 'all';
    return SingleChildScrollView(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          _buildSectionHeader('Export & Interchange'),
          const SizedBox(height: 4),
          Wrap(
            spacing: 6,
            runSpacing: 4,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: <Widget>[
              _buildExportGroupLabel(
                'pref_wav_bit_depth_label_badge',
                'Bit Depth:',
                onDoubleTap: () => updateState(() => _selectedBitDepth = 16),
              ),
              _buildPrefChoiceChip(
                key: const Key('pref_wav_bit_depth_16'),
                label: '16-Bit WAV',
                selected: _selectedBitDepth == 16,
                onSelected: (_) => updateState(() => _selectedBitDepth = 16),
                onDoubleTap: () => updateState(() => _selectedBitDepth = 16),
              ),
              _buildPrefChoiceChip(
                key: const Key('pref_wav_bit_depth_24'),
                label: '24-Bit WAV',
                selected: _selectedBitDepth == 24,
                onSelected: (_) => updateState(() => _selectedBitDepth = 24),
                onDoubleTap: () => updateState(() => _selectedBitDepth = 16),
              ),
              _buildExportElevatedBtn(
                key: const Key('pref_export_wav_master_btn'),
                icon: TonaIcon.musicLibrary,
                label:
                    effectiveExportTrack == 'all'
                        ? 'Export WAV Master'
                        : 'Export $effectiveExportTrack WAV',
                onPressed: _isExporting ? null : _exportWavMaster,
              ),
              _buildExportElevatedBtn(
                key: const Key('pref_export_wav_stems_btn'),
                icon: TonaIcon.equalizer,
                label: 'Export WAV Stems',
                onPressed: _isExporting ? null : _exportWavStems,
              ),
            ],
          ),
          const SizedBox(height: 4),
          Wrap(
            spacing: 8,
            runSpacing: 4,
            children: <Widget>[
              _buildExportElevatedBtn(
                key: const Key('pref_export_midi_btn'),
                icon: TonaIcon.piano,
                label: 'Export MIDI (.mid)',
                onPressed: _isExporting ? null : _exportMidiSmf,
              ),
              _buildExportElevatedBtn(
                key: const Key('pref_export_als_btn'),
                icon: TonaIcon.layers,
                label: 'Export Live Set (.als)',
                onPressed: _isExporting ? null : _exportAbletonAls,
              ),
              _buildExportElevatedBtn(
                key: const Key('pref_export_tona_v3_btn'),
                icon: TonaIcon.archive,
                label: 'Export .tona Bundle',
                onPressed: _isExporting ? null : _exportTonaBundle,
              ),
            ],
          ),
          const SizedBox(height: 4),
          Wrap(
            spacing: 6,
            runSpacing: 4,
            children: <Widget>[
              _buildImportOutlinedBtn(
                key: const Key('pref_import_tona_v3_btn'),
                icon: TonaIcon.archive,
                label: 'Import .tona Bundle',
                onPressed: _isExporting ? null : _importTonaBundle,
              ),
              _buildImportOutlinedBtn(
                key: const Key('pref_import_midi_btn'),
                icon: TonaIcon.musicLibrary,
                label: 'Import MIDI (.mid)',
                onPressed: _isExporting ? null : _importMidiSmf,
              ),
              _buildPrefChoiceChip(
                key: const Key('pref_import_midi_append_chip'),
                label: 'Append MIDI Tracks',
                selected: _appendMidiOnImport,
                onSelected:
                    (bool sel) => updateState(() => _appendMidiOnImport = sel),
              ),
              _buildImportOutlinedBtn(
                key: const Key('pref_import_als_btn'),
                icon: TonaIcon.layers,
                label: 'Import Live Set (.als)',
                onPressed: _isExporting ? null : _importAbletonAls,
              ),
              _buildImportOutlinedBtn(
                key: const Key('pref_import_sample_wav_btn'),
                icon: TonaIcon.waveform,
                label: 'Import Audio Sample',
                onPressed: _isExporting ? null : _importSampleWav,
              ),
            ],
          ),
          const SizedBox(height: 4),
          Wrap(
            spacing: 6,
            runSpacing: 4,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: <Widget>[
              _buildExportGroupLabel(
                'pref_export_scope_label_badge',
                'Scope:',
                onDoubleTap:
                    () => updateState(() => _selectedExportRange = 'full'),
              ),
              _buildPrefChoiceChip(
                key: const Key('pref_export_range_full'),
                label: 'Full Song',
                selected: _selectedExportRange == 'full',
                onSelected:
                    (_) => updateState(() => _selectedExportRange = 'full'),
                onDoubleTap:
                    () => updateState(() => _selectedExportRange = 'full'),
              ),
              _buildPrefChoiceChip(
                key: const Key('pref_export_range_loop'),
                label: 'Active Loop',
                selected: _selectedExportRange == 'loop',
                onSelected:
                    (_) => updateState(() => _selectedExportRange = 'loop'),
                onDoubleTap:
                    () => updateState(() => _selectedExportRange = 'full'),
              ),
              for (final sec in sections)
                () {
                  final cleanSec = sec.name.replaceFirst('#', '').trim();
                  return _buildPrefChoiceChip(
                    key: Key('pref_export_range_section_$cleanSec'),
                    label: '#$cleanSec',
                    selected:
                        _selectedExportRange == 'section:$cleanSec' ||
                        _selectedExportRange == 'section:${sec.name}',
                    onSelected:
                        (_) => updateState(
                          () => _selectedExportRange = 'section:$cleanSec',
                        ),
                    onDoubleTap:
                        () => updateState(() => _selectedExportRange = 'full'),
                  );
                }(),
            ],
          ),
          const SizedBox(height: 4),
          Wrap(
            spacing: 6,
            runSpacing: 4,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: <Widget>[
              _buildExportGroupLabel(
                'pref_export_target_label_badge',
                'Target:',
                onDoubleTap:
                    () => updateState(() => _selectedExportTrack = 'all'),
              ),
              _buildPrefChoiceChip(
                key: const Key('pref_export_track_all'),
                label: 'Master Mix',
                selected: effectiveExportTrack == 'all',
                onSelected:
                    (_) => updateState(() => _selectedExportTrack = 'all'),
                onDoubleTap:
                    () => updateState(() => _selectedExportTrack = 'all'),
              ),
              for (final trk in tracks)
                _buildPrefChoiceChip(
                  key: Key('pref_export_track_$trk'),
                  label: 'Track: $trk',
                  selected: _selectedExportTrack == trk,
                  onSelected:
                      (_) => updateState(() => _selectedExportTrack = trk),
                  onDoubleTap:
                      () => updateState(() => _selectedExportTrack = 'all'),
                ),
              _buildImportOutlinedBtn(
                key: const Key('pref_export_track_vs_btn'),
                icon: TonaIcon.code,
                label:
                    effectiveExportTrack == 'all'
                        ? 'Export main.tona'
                        : 'Export $effectiveExportTrack.tona',
                onPressed: _isExporting ? null : _exportSelectedScriptVs,
              ),
            ],
          ),
          if (widget.controller != null) ...<Widget>[
            const SizedBox(height: 8),
            _buildSectionHeader('Persistent Project Workspace'),
            const SizedBox(height: 4),
            Builder(
              builder: (BuildContext context) {
                final c = widget.controller;
                if (c == null) return const SizedBox.shrink();
                final rev = '${c.localWalRevision}';
                if (MediaQuery.sizeOf(context).width < 600.0) {
                  return Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: <Widget>[
                      _buildInfoRow('Project Session', c.sessionTitle),
                      if (!_isWeb)
                        _buildInfoRow('Storage Path', c.bridge.storageDirPath),
                      _buildInfoRow(
                        'Project Snapshot',
                        c.jjWorkingCopyChangeId,
                      ),
                      _buildInfoRow('Revision', rev),
                    ],
                  );
                }
                return Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    Row(
                      children: <Widget>[
                        Expanded(
                          child: _buildInfoRow(
                            'Project Session',
                            c.sessionTitle,
                          ),
                        ),
                        const SizedBox(width: 12),
                        Expanded(
                          child: _buildInfoRow(
                            'Project Snapshot',
                            c.jjWorkingCopyChangeId,
                          ),
                        ),
                      ],
                    ),
                    Row(
                      children: <Widget>[
                        Expanded(
                          flex: 1,
                          child: _buildInfoRow('Revision', rev),
                        ),
                        if (!_isWeb) ...<Widget>[
                          const SizedBox(width: 12),
                          Expanded(
                            flex: 3,
                            child: _buildInfoRow(
                              'Storage Path',
                              c.bridge.storageDirPath,
                            ),
                          ),
                        ],
                      ],
                    ),
                  ],
                );
              },
            ),
          ],
          const SizedBox(height: 4),
          _buildSectionTitle('Version History'),
          const SizedBox(height: 4),
          if (!_isWeb) ...<Widget>[
            _buildTextFieldRow(
              label: 'Default Project Workspace Directory',
              value: ws.defaultProjectDirectory,
              defaultValue:
                  const WorkspaceAndFilePreferences().defaultProjectDirectory,
              onChanged: (String val) {
                _updatePrefs(
                  _prefs.copyWith(
                    workspace: ws.copyWith(defaultProjectDirectory: val),
                  ),
                );
                unawaited(
                  widget.controller?.preferencesVm.setLocalStoragePath(val) ??
                      Future<void>.value(),
                );
              },
            ),
            const SizedBox(height: 6),
          ],
          _buildSwitchRow(
            title: 'Auto-Save Project Snapshot on Edit',
            subtitle:
                'Automatically records project snapshots on parameter changes, clip edits, and @Agent commits',
            value: ws.autoSnapshotJjWorkingCopy,
            defaultValue: true,
            onChanged:
                (bool val) => _updatePrefs(
                  _prefs.copyWith(
                    workspace: ws.copyWith(autoSnapshotJjWorkingCopy: val),
                  ),
                ),
          ),
          _buildSwitchRow(
            title: 'Deduplicate Audio Samples',
            subtitle:
                'Shares identical audio files across branches and project forks without duplicating disk space',
            value: ws.casDeduplicateSamples,
            defaultValue: true,
            onChanged:
                (bool val) => _updatePrefs(
                  _prefs.copyWith(
                    workspace: ws.copyWith(casDeduplicateSamples: val),
                  ),
                ),
          ),
        ],
      ),
    );
  }

  Widget _buildCollabTab() {
    final collab = _prefs.collab;
    return ListView(
      children: <Widget>[
        _buildSectionTitle('Collaboration & Session Roles'),
        const SizedBox(height: 12),
        _buildDropdownRow(
          key: const Key('pref_collab_backend_mode_dropdown'),
          label: 'Collaboration Mode',
          value: collab.backendMode.displayName,
          defaultValue: StudioBackendMode.values.first.displayName,
          items: <String>[
            for (final m in StudioBackendMode.values) m.displayName,
          ],
          onChanged: (String? val) {
            if (val != null) {
              final mode = StudioBackendMode.values.firstWhere(
                (StudioBackendMode m) => m.displayName == val,
              );
              _updatePrefs(
                _prefs.copyWith(collab: collab.copyWith(backendMode: mode)),
              );
            }
          },
        ),
        const SizedBox(height: 16),
        _buildTextFieldRow(
          label: 'Collaborative Server HTTP URL',
          value: collab.customServerHttpUrl,
          defaultValue:
              const CollaborationAndServerPreferences().customServerHttpUrl,
          onChanged:
              (String val) => _updatePrefs(
                _prefs.copyWith(
                  collab: collab.copyWith(customServerHttpUrl: val),
                ),
              ),
        ),
        const SizedBox(height: 16),
        _buildTextFieldRow(
          label: AppConstants.collabAuthTokenFieldLabel,
          value: collab.serverAuthToken,
          defaultValue: '',
          obscureText: true,
          hintText: 'Optional Bearer / WS token (--auth-token)',
          onChanged:
              (String val) => _updatePrefs(
                _prefs.copyWith(collab: collab.copyWith(serverAuthToken: val)),
              ),
        ),
        const SizedBox(height: 16),
        _buildDropdownRow(
          key: const Key('pref_collab_session_role_dropdown'),
          label: 'Session Role',
          value: collab.defaultSessionRole.displayName,
          defaultValue: SessionRole.owner.displayName,
          items: <String>[for (final r in SessionRole.values) r.displayName],
          onChanged: (String? val) {
            if (val != null) {
              final role = SessionRole.values.firstWhere(
                (SessionRole r) => r.displayName == val,
              );
              widget.controller?.setActiveSessionRole(role);
              _updatePrefs(
                _prefs.copyWith(
                  collab: collab.copyWith(defaultSessionRole: role),
                ),
              );
            }
          },
        ),
        const SizedBox(height: 16),
        _buildDropdownRow(
          key: const Key('pref_collab_agent_policy_dropdown'),
          label: '@Agent Room Policy',
          value: collab.agentRoomPolicy.displayName,
          defaultValue: AgentRoomPolicy.values.first.displayName,
          items: <String>[
            for (final p in AgentRoomPolicy.values) p.displayName,
          ],
          onChanged: (String? val) {
            if (val != null) {
              final policy = AgentRoomPolicy.values.firstWhere(
                (AgentRoomPolicy p) => p.displayName == val,
              );
              _updatePrefs(
                _prefs.copyWith(
                  collab: collab.copyWith(agentRoomPolicy: policy),
                ),
              );
            }
          },
        ),
        const SizedBox(height: 12),
        _buildSwitchRow(
          title: 'Instant Fork for Viewers & Reviewers',
          subtitle:
              'Routes viewer and reviewer parameter tweaks to private Cue 3/4 and offers a 1-click project fork',
          value: collab.autoForkOnReadOnlyEdit,
          defaultValue: true,
          onChanged:
              (bool val) => _updatePrefs(
                _prefs.copyWith(
                  collab: collab.copyWith(autoForkOnReadOnlyEdit: val),
                ),
              ),
        ),
      ],
    );
  }

  Widget _buildInfoBadge(Key key, String text, Color color, [FontWeight? fw]) =>
      Container(
        key: key,
        height: 20.0,
        padding: const EdgeInsets.symmetric(horizontal: 6.0),
        decoration: _kPrefTransparentBadgeDeco,
        child: Center(
          widthFactor: 1.0,
          child: Text(
            text,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              color: color,
              fontSize: 11.0,
              height: 1.0,
              fontWeight: fw,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
        ),
      );

  Widget _buildInfoRow(String label, String value) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 2),
    child: Row(
      mainAxisAlignment: MainAxisAlignment.spaceBetween,
      children: <Widget>[
        _buildInfoBadge(
          Key('pref_workspace_info_label_$label'),
          label,
          _studioTheme.secondaryText,
        ),
        const SizedBox(width: 8),
        Flexible(
          child: _buildInfoBadge(
            Key('pref_workspace_info_value_$label'),
            value,
            _studioTheme.primaryText,
            FontWeight.w600,
          ),
        ),
      ],
    ),
  );

  Widget _buildSectionHeader(String title) => _buildSectionTitle(title);

  Widget _buildSwitchRow({
    required String title,
    required String subtitle,
    required bool value,
    required ValueChanged<bool> onChanged,
    bool? defaultValue,
  }) {
    final studioTheme = _studioTheme;
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    void handleReset() => onChanged(defaultValue ?? !value);
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 2),
      child: Row(
        children: <Widget>[
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                GestureDetector(
                  key: Key('pref_toggle_title_badge_$title'),
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: handleReset,
                  child: Container(
                    key: Key('pref_switch_title_badge_$title'),
                    height: 18.0,
                    padding: const EdgeInsets.symmetric(horizontal: 6.0),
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
                          fontSize: 11.5,
                          height: 1.0,
                          fontWeight: FontWeight.w600,
                          color: studioTheme.primaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                      ),
                    ),
                  ),
                ),
                const SizedBox(height: 1),
                GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: handleReset,
                  child: Container(
                    key: Key('pref_switch_subtitle_badge_$title'),
                    constraints: const BoxConstraints(minHeight: 16.0),
                    padding: const EdgeInsets.symmetric(
                      horizontal: 6.0,
                      vertical: 1.5,
                    ),
                    decoration: BoxDecoration(
                      color: Colors.transparent,
                      borderRadius: BorderRadius.circular(5.0),
                      border: Border.all(color: Colors.transparent, width: 0.8),
                    ),
                    alignment: Alignment.centerLeft,
                    child: Text(
                      subtitle,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                        fontSize: 10.5,
                        height: 1.2,
                        color: studioTheme.secondaryText,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ),
          SizedBox(
            height: 32.0,
            child: Switch(
              key: Key('pref_switch_$title'),
              value: value,
              activeThumbColor: _activeCyan,
              activeTrackColor: _activeCyan.withValues(
                alpha: isLight ? 0.25 : 0.35,
              ),
              inactiveThumbColor: studioTheme.secondaryText,
              inactiveTrackColor: studioTheme.interactiveSurface,
              materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
              onChanged: onChanged,
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildWebPluginsTab() {
    return ListView(
      children: <Widget>[
        _buildWebWasmDspPluginSection(_prefs.audio, _studioTheme),
      ],
    );
  }
}
