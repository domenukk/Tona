part of 'export_studio_modal.dart';

extension _ExportStudioModalControlsExt on _ExportStudioModalState {
  String _formatExportSampleRate(int sr) =>
      sr == 44100 ? '44.1 kHz' : '${sr ~/ 1000} kHz';

  Widget _buildOptionPill({
    required Key key,
    required String label,
    required bool selected,
    required StudioThemeData theme,
    required Color accent,
    required double minHeight,
    required VoidCallback onTap,
  }) {
    final isLight =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final unselectedFill = theme.interactiveSurface.withValues(
      alpha: isLight ? 0.55 : 0.42,
    );
    return TonaZeroLatencyTap(
      key: key,
      onTap: _isBusy ? null : onTap,
      borderRadius: BorderRadius.circular(5.0),
      child: Container(
        constraints: BoxConstraints(minWidth: minHeight, minHeight: minHeight),
        padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 4.0),
        decoration: BoxDecoration(
          color:
              selected
                  ? accent.withValues(alpha: isLight ? 0.18 : 0.24)
                  : unselectedFill,
          borderRadius: BorderRadius.circular(5.0),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          mainAxisAlignment: MainAxisAlignment.center,
          children: <Widget>[
            Text(
              label,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                height: 1.0,
                fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
                color: selected ? accent : theme.secondaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildFormatActionTile({
    required Key key,
    required TonaIcon icon,
    required String title,
    required String detail,
    required StudioThemeData theme,
    required double minHeight,
    required VoidCallback onTap,
    double? fixedWidth,
  }) {
    final tile = TonaZeroLatencyTap(
      key: key,
      onTap: _isBusy ? null : onTap,
      borderRadius: BorderRadius.circular(6.0),
      child: Container(
        width: fixedWidth,
        constraints: BoxConstraints(
          minWidth: fixedWidth ?? 148.0,
          minHeight: minHeight < 40.0 ? 42.0 : minHeight + 6.0,
        ),
        padding: const EdgeInsets.symmetric(horizontal: 8.0, vertical: 6.0),
        decoration: BoxDecoration(
          color: theme.card,
          borderRadius: BorderRadius.circular(6.0),
        ),
        child: Row(
          mainAxisSize:
              fixedWidth != null ? MainAxisSize.max : MainAxisSize.min,
          children: <Widget>[
            TonaSvgIcon(
              icon,
              size: 12.5,
              color: theme.secondaryText,
              excludeSemantics: true,
            ),
            const SizedBox(width: 5.5),
            Flexible(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text(
                    title,
                    maxLines: 1,
                    softWrap: false,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.15,
                      letterSpacing: title.length >= 20 ? -0.25 : 0.0,
                      fontWeight: FontWeight.w700,
                      color: theme.primaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                  const SizedBox(height: 1.5),
                  Text(
                    detail,
                    maxLines: 1,
                    softWrap: false,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 10.0,
                      height: 1.1,
                      letterSpacing: detail.length >= 18 ? -0.2 : 0.0,
                      color: theme.secondaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
    return tile;
  }

  Widget _buildSettingRow({
    required String label,
    required StudioThemeData theme,
    required List<Widget> children,
  }) {
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        SizedBox(
          width: 78.0,
          child: Padding(
            padding: const EdgeInsets.only(top: 7.0),
            child: Text(
              label,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                height: 1.0,
                fontWeight: FontWeight.w600,
                color: theme.secondaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
        ),
        Expanded(
          child: Wrap(
            spacing: 4.0,
            runSpacing: 4.0,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: children,
          ),
        ),
      ],
    );
  }

  Widget _buildSceneStripRow({
    required StudioThemeData theme,
    required List<Widget> children,
  }) {
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: <Widget>[
        SizedBox(
          width: 78.0,
          child: Padding(
            padding: const EdgeInsets.only(top: 7.0),
            child: Text(
              'Scene',
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.0,
                height: 1.0,
                fontWeight: FontWeight.w600,
                color: theme.secondaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ),
        ),
        Expanded(
          child: KeyedSubtree(
            key: const Key('export_studio_scene_scroll'),
            child: Wrap(
              spacing: 4.0,
              runSpacing: 4.0,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: children,
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildExportFormatsGrid({
    required StudioThemeData theme,
    required double targetFloor,
    required String durationText,
  }) {
    final gifDims = resolveStudioGifExportDimensions(_aspectRatio);
    return LayoutBuilder(
      builder: (BuildContext context, BoxConstraints constraints) {
        const gap = 6.0;
        final maxW = constraints.maxWidth;
        final columns = maxW >= 620.0 ? 4 : (maxW >= 320.0 ? 2 : 1);
        final tileWidth = ((maxW - gap * (columns - 1)) / columns).clamp(
          120.0,
          maxW,
        );
        return Wrap(
          key: const Key('export_studio_formats_grid'),
          spacing: gap,
          runSpacing: 6.0,
          children: <Widget>[
            _buildFormatActionTile(
              key: const Key('export_studio_wav_btn'),
              icon: TonaIcon.waveform,
              title: 'WAV Master',
              detail:
                  '$_bitDepth-bit · ${_formatExportSampleRate(_sampleRate)}',
              theme: theme,
              minHeight: targetFloor,
              fixedWidth: tileWidth,
              onTap: _exportWav,
            ),
            _buildFormatActionTile(
              key: const Key('export_studio_flac_btn'),
              icon: TonaIcon.musicLibrary,
              title: 'FLAC Lossless',
              detail:
                  '${_bitDepth == 32 ? 24 : _bitDepth}-bit · ${_formatExportSampleRate(_sampleRate)}',
              theme: theme,
              minHeight: targetFloor,
              fixedWidth: tileWidth,
              onTap: _exportFlac,
            ),
            _buildFormatActionTile(
              key: const Key('export_studio_stems_zip_btn'),
              icon: TonaIcon.equalizer,
              title: 'Stems ZIP',
              detail: 'All tracks · ${_stemsFormat.wireSlug.toUpperCase()}',
              theme: theme,
              minHeight: targetFloor,
              fixedWidth: tileWidth,
              onTap: _exportStemsZip,
            ),
            _buildFormatActionTile(
              key: const Key('export_studio_midi_btn'),
              icon: TonaIcon.piano,
              title: 'MIDI File (.mid)',
              detail: 'Multi-track SMF',
              theme: theme,
              minHeight: targetFloor,
              fixedWidth: tileWidth,
              onTap: _exportMidi,
            ),
            _buildFormatActionTile(
              key: const Key('export_studio_als_btn'),
              icon: TonaIcon.layers,
              title: 'Live Set (.als)',
              detail: 'Tracks & automation',
              theme: theme,
              minHeight: targetFloor,
              fixedWidth: tileWidth,
              onTap: _exportAls,
            ),
            _buildFormatActionTile(
              key: const Key('export_studio_video_btn'),
              icon: TonaIcon.monitor,
              title: _isWeb ? 'Video (WebM)' : 'Video (${_videoFormat.label})',
              detail:
                  '${_aspectRatio.width}×${_aspectRatio.height} · $_videoFps FPS',
              theme: theme,
              minHeight: targetFloor,
              fixedWidth: tileWidth,
              onTap: _exportVideo,
            ),
            _buildFormatActionTile(
              key: const Key('export_studio_gif_btn'),
              icon: TonaIcon.sparkles,
              title: 'Animated GIF',
              detail: '${gifDims.width}×${gifDims.height} · $durationText',
              theme: theme,
              minHeight: targetFloor,
              fixedWidth: tileWidth,
              onTap: _exportGif,
            ),
            _buildFormatActionTile(
              key: const Key('export_studio_tona_btn'),
              icon: TonaIcon.archive,
              title: 'Project (.tona)',
              detail: 'Seekable v3 bundle',
              theme: theme,
              minHeight: targetFloor,
              fixedWidth: tileWidth,
              onTap: _exportTonaBundle,
            ),
          ],
        );
      },
    );
  }

  Widget _buildExportStudioDialog(BuildContext context) {
    final screenWidth = MediaQuery.sizeOf(context).width;
    final isMobile = screenWidth < 600.0;
    final targetFloor = isMobile ? 40.0 : 28.0;

    return ListenableBuilder(
      listenable: widget.controller,
      builder: (BuildContext context, _) {
        final theme = _resolveTheme(context);
        final isLight =
            theme.mode == StudioThemeMode.abletonLight ||
            theme.background.computeLuminance() > 0.45;
        final accent = isLight ? const Color(0xFF0369A1) : theme.accentCyan;
        final errColor =
            isLight ? const Color(0xFFB91C1C) : AppConstants.statusError;
        final durationText = formatExportDurationReadout(
          _activeScopeDurationSeconds(),
        );
        final sections = widget.controller.lens.sections;

        void dismissModal() {
          Navigator.maybeOf(context)?.maybePop();
        }

        return CallbackShortcuts(
          bindings: <ShortcutActivator, VoidCallback>{
            const SingleActivator(LogicalKeyboardKey.escape): dismissModal,
          },
          child: Actions(
            actions: <Type, Action<Intent>>{
              DismissIntent: CallbackAction<DismissIntent>(
                onInvoke: (_) {
                  dismissModal();
                  return null;
                },
              ),
            },
            child: FocusTraversalGroup(
              policy: WidgetOrderTraversalPolicy(),
              child: Focus(
                autofocus: true,
                skipTraversal: true,
                child: Dialog(
                  key: const Key('export_studio_modal'),
                  backgroundColor: theme.surface,
                  surfaceTintColor: Colors.transparent,
                  insetPadding: EdgeInsets.symmetric(
                    horizontal: isMobile ? 10.0 : 24.0,
                    vertical: isMobile ? 12.0 : 16.0,
                  ),
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(10.0),
                    side: const BorderSide(
                      color: Colors.transparent,
                      width: 0.8,
                    ),
                  ),
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(
                      maxWidth: 880.0,
                      maxHeight: 680.0,
                    ),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 16.0,
                        vertical: 12.0,
                      ),
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: <Widget>[
                          Row(
                            children: <Widget>[
                              TonaSvgIcon(
                                TonaIcon.download,
                                size: 15.0,
                                color: theme.secondaryText,
                                excludeSemantics: true,
                              ),
                              const SizedBox(width: 8.0),
                              Expanded(
                                child: Row(
                                  mainAxisSize: MainAxisSize.min,
                                  children: <Widget>[
                                    Flexible(
                                      child: Text(
                                        'Export Studio',
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 13.5,
                                          fontWeight: FontWeight.w700,
                                          color: theme.primaryText,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                        ),
                                      ),
                                    ),
                                    if (!isMobile) ...<Widget>[
                                      const SizedBox(width: 10.0),
                                      _buildOptionPill(
                                        key: const Key(
                                          'export_studio_tab_export',
                                        ),
                                        label: 'Export',
                                        selected: !_showImportTab,
                                        theme: theme,
                                        accent: accent,
                                        minHeight: 26.0,
                                        onTap:
                                            () => _updateExportState(
                                              () => _showImportTab = false,
                                            ),
                                      ),
                                      const SizedBox(width: 4.0),
                                      _buildOptionPill(
                                        key: const Key(
                                          'export_studio_tab_import',
                                        ),
                                        label: 'Import & Files',
                                        selected: _showImportTab,
                                        theme: theme,
                                        accent: accent,
                                        minHeight: 26.0,
                                        onTap:
                                            () => _updateExportState(
                                              () => _showImportTab = true,
                                            ),
                                      ),
                                    ],
                                  ],
                                ),
                              ),
                              SizedBox(
                                width: 68.0,
                                child: Text(
                                  durationText,
                                  key: const Key(
                                    'export_studio_duration_readout',
                                  ),
                                  textAlign: TextAlign.right,
                                  style: TextStyle(
                                    fontFamily: AppConstants.monoFontFamily,
                                    fontSize: 11.0,
                                    fontWeight: FontWeight.w700,
                                    color: theme.secondaryText,
                                    fontFeatures: const <FontFeature>[
                                      FontFeature.tabularFigures(),
                                    ],
                                  ),
                                ),
                              ),
                              const SizedBox(width: 8.0),
                              TonaZeroLatencyTap(
                                key: const Key('export_studio_primary_wav_cta'),
                                onTap: _isBusy ? null : _exportWav,
                                borderRadius: BorderRadius.circular(5.0),
                                child: Container(
                                  height: targetFloor,
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 10.0,
                                  ),
                                  decoration: BoxDecoration(
                                    color: theme.accentAmber,
                                    borderRadius: BorderRadius.circular(5.0),
                                  ),
                                  alignment: Alignment.center,
                                  child: const Text(
                                    'Export WAV',
                                    style: TextStyle(
                                      fontFamily: AppConstants.uiFontFamily,
                                      fontSize: 11.5,
                                      fontWeight: FontWeight.w700,
                                      fontFeatures: <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                      color: Color(0xFF141416),
                                    ),
                                  ),
                                ),
                              ),
                              const SizedBox(width: 6.0),
                              TonaZeroLatencyTap(
                                key: const Key('export_studio_close_btn'),
                                semanticLabel: 'Close Export Studio',
                                onTap: dismissModal,
                                borderRadius: BorderRadius.circular(5.0),
                                child: Container(
                                  width: targetFloor,
                                  height: targetFloor,
                                  alignment: Alignment.center,
                                  color: Colors.transparent,
                                  child: TonaSvgIcon(
                                    TonaIcon.close,
                                    size: 14.0,
                                    color: theme.secondaryText,
                                  ),
                                ),
                              ),
                            ],
                          ),
                          if (isMobile) ...<Widget>[
                            const SizedBox(height: 8.0),
                            Row(
                              children: <Widget>[
                                _buildOptionPill(
                                  key: const Key('export_studio_tab_export'),
                                  label: 'Export',
                                  selected: !_showImportTab,
                                  theme: theme,
                                  accent: accent,
                                  minHeight: targetFloor,
                                  onTap:
                                      () => _updateExportState(
                                        () => _showImportTab = false,
                                      ),
                                ),
                                const SizedBox(width: 6.0),
                                _buildOptionPill(
                                  key: const Key('export_studio_tab_import'),
                                  label: 'Import & Files',
                                  selected: _showImportTab,
                                  theme: theme,
                                  accent: accent,
                                  minHeight: targetFloor,
                                  onTap:
                                      () => _updateExportState(
                                        () => _showImportTab = true,
                                      ),
                                ),
                              ],
                            ),
                          ],
                          if (_statusText != null ||
                              _activeExportBannerError != null) ...<Widget>[
                            const SizedBox(height: 8.0),
                            Builder(
                              builder: (BuildContext _) {
                                final bannerErr = _activeExportBannerError;
                                final isError = bannerErr != null;
                                final bannerMsg =
                                    bannerErr ?? _statusText ?? '';
                                final tone = isError ? errColor : accent;
                                return Semantics(
                                  container: true,
                                  liveRegion: isError,
                                  label: bannerMsg,
                                  child: Container(
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 10.0,
                                      vertical: 7.0,
                                    ),
                                    decoration: BoxDecoration(
                                      color: tone.withValues(alpha: 0.12),
                                      borderRadius: BorderRadius.circular(6.0),
                                    ),
                                    child: Row(
                                      children: <Widget>[
                                        Expanded(
                                          child: Text(
                                            bannerMsg,
                                            key: Key(
                                              isError
                                                  ? 'export_studio_error_text'
                                                  : 'export_studio_status_text',
                                            ),
                                            maxLines: 3,
                                            overflow: TextOverflow.ellipsis,
                                            style: TextStyle(
                                              fontFamily:
                                                  AppConstants.uiFontFamily,
                                              fontSize: 11.0,
                                              height: 1.3,
                                              fontWeight: FontWeight.w500,
                                              fontFeatures: const <FontFeature>[
                                                FontFeature.tabularFigures(),
                                              ],
                                              color: tone,
                                            ),
                                          ),
                                        ),
                                        if (isError &&
                                            _hasProgressionLoopError) ...<
                                          Widget
                                        >[
                                          const SizedBox(width: 8.0),
                                          TonaZeroLatencyTap(
                                            key: const Key(
                                              'export_studio_autofix_loop_btn',
                                            ),
                                            onTap:
                                                _isBusy
                                                    ? null
                                                    : _autoFixProgressionLoops,
                                            borderRadius: BorderRadius.circular(
                                              5.0,
                                            ),
                                            child: Container(
                                              height: 24.0,
                                              padding:
                                                  const EdgeInsets.symmetric(
                                                    horizontal: 8.0,
                                                  ),
                                              decoration: BoxDecoration(
                                                color: theme.accentAmber,
                                                borderRadius:
                                                    BorderRadius.circular(5.0),
                                              ),
                                              alignment: Alignment.center,
                                              child: const Text(
                                                'Fix Loop',
                                                style: TextStyle(
                                                  fontFamily:
                                                      AppConstants.uiFontFamily,
                                                  fontSize: 10.5,
                                                  fontWeight: FontWeight.w700,
                                                  fontFeatures: <FontFeature>[
                                                    FontFeature.tabularFigures(),
                                                  ],
                                                  color: Color(0xFF141416),
                                                ),
                                              ),
                                            ),
                                          ),
                                        ],
                                        if (isError &&
                                            _firstCompileErrorLine !=
                                                null) ...<Widget>[
                                          const SizedBox(width: 6.0),
                                          TonaZeroLatencyTap(
                                            key: const Key(
                                              'export_studio_open_code_btn',
                                            ),
                                            onTap: _openCodeAtErrorLine,
                                            borderRadius: BorderRadius.circular(
                                              5.0,
                                            ),
                                            child: Container(
                                              height: 24.0,
                                              padding:
                                                  const EdgeInsets.symmetric(
                                                    horizontal: 8.0,
                                                  ),
                                              decoration: BoxDecoration(
                                                color: theme.interactiveSurface,
                                                borderRadius:
                                                    BorderRadius.circular(5.0),
                                              ),
                                              alignment: Alignment.center,
                                              child: Text(
                                                'Open Code',
                                                style: TextStyle(
                                                  fontFamily:
                                                      AppConstants.uiFontFamily,
                                                  fontSize: 10.5,
                                                  fontWeight: FontWeight.w600,
                                                  fontFeatures: const <
                                                    FontFeature
                                                  >[
                                                    FontFeature.tabularFigures(),
                                                  ],
                                                  color: theme.primaryText,
                                                ),
                                              ),
                                            ),
                                          ),
                                        ],
                                      ],
                                    ),
                                  ),
                                );
                              },
                            ),
                          ],
                          const SizedBox(height: 8.0),
                          Flexible(
                            child: SingleChildScrollView(
                              child:
                                  _showImportTab
                                      ? _buildImportAndFilesBody(
                                        theme: theme,
                                        accent: accent,
                                        targetFloor: targetFloor,
                                      )
                                      : _buildCleanExportBody(
                                        theme: theme,
                                        accent: accent,
                                        targetFloor: targetFloor,
                                        durationText: durationText,
                                        sections: sections,
                                      ),
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _buildImportChip({
    required Key key,
    required TonaIcon icon,
    required String label,
    required StudioThemeData theme,
    required double minHeight,
    required VoidCallback onTap,
  }) {
    return TonaZeroLatencyTap(
      key: key,
      onTap: _isBusy ? null : onTap,
      borderRadius: BorderRadius.circular(5.0),
      child: Container(
        constraints: BoxConstraints(minWidth: minHeight, minHeight: minHeight),
        padding: const EdgeInsets.symmetric(horizontal: 10.0, vertical: 6.0),
        decoration: BoxDecoration(
          color: theme.card,
          borderRadius: BorderRadius.circular(5.0),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            TonaSvgIcon(
              icon,
              size: 13.0,
              color: theme.secondaryText,
              excludeSemantics: true,
            ),
            const SizedBox(width: 6.0),
            Text(
              label,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 10.5,
                height: 1.0,
                fontWeight: FontWeight.w600,
                color: theme.primaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ],
        ),
      ),
    );
  }
}
