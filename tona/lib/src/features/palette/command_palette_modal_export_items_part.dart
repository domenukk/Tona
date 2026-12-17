part of 'command_palette_modal.dart';

typedef _PaletteNavEntry =
    ({
      String id,
      String title,
      String subtitle,
      String badge,
      TonaIcon icon,
      List<String> kw,
      VoidCallback run,
    });

extension _CommandPaletteModalExportItemsExt on CommandPaletteModalState {
  BuildContext? _resolvePaletteDialogContext() {
    final navCtx =
        _lastNavigatorContext ??
        (mounted ? Navigator.maybeOf(context)?.context ?? context : null);
    return (navCtx != null && navCtx.mounted) ? navCtx : null;
  }

  Future<void> _quickExportAndDownload(
    TonaStudioController ctrl,
    String extension,
    String mimeType,
    Future<List<int>> Function() produce,
  ) async {
    try {
      final stem = StudioExportFileSaver.sanitizeExportFileStem(
        ctrl.sessionTitle,
      );
      final bytes = await produce();
      await StudioExportFileSaver.saveOrDownload(
        filename: '$stem.$extension',
        bytes: bytes,
        mimeType: mimeType,
        desktopStorageDir: ctrl.bridge.storageDirPath,
      );
    } on Object catch (e) {
      debugPrint('[CommandPalette] Quick export (.$extension) failed: $e');
      ctrl.setStatusBanner('Export (.$extension) failed: $e');
    }
  }

  Future<void> _runGuardedPaletteImportOrVideo(
    TonaStudioController ctrl,
    String label,
    Future<void> Function() action,
  ) async {
    try {
      await action();
    } on Object catch (e) {
      debugPrint('[CommandPalette] $label failed: $e');
      ctrl.setStatusBanner('$label failed: $e');
    }
  }

  List<_PaletteNavEntry> _buildExportAndMidiPaletteNavEntries(
    TonaStudioController ctrl,
  ) {
    return <_PaletteNavEntry>[
      (
        id: 'action_open_export_studio',
        title: 'Open Export Studio',
        subtitle: 'Audio, Stems, MIDI, Live Set, Video & GIF',
        badge: 'Export',
        icon: TonaIcon.download,
        kw: const <String>[
          'export',
          'render',
          'bounce',
          'download',
          'wav',
          'flac',
          'stems',
          'zip',
          'midi',
          'als',
          'video',
          'gif',
          'tona',
        ],
        run: () {
          final dlgCtx = _resolvePaletteDialogContext();
          if (dlgCtx != null) {
            unawaited(ExportStudioModal.show(dlgCtx, ctrl));
          }
        },
      ),
      (
        id: 'action_export_wav',
        title: 'Export WAV Master (.wav)',
        subtitle: 'Master Mix',
        badge: 'WAV',
        icon: TonaIcon.waveform,
        kw: const <String>['export', 'wav', 'audio', 'master', 'bounce'],
        run:
            () => unawaited(
              _quickExportAndDownload(
                ctrl,
                'wav',
                'audio/wav',
                ctrl.exportWavMaster,
              ),
            ),
      ),
      (
        id: 'action_export_flac',
        title: 'Export FLAC Lossless (.flac)',
        subtitle: 'Lossless Master',
        badge: 'FLAC',
        icon: TonaIcon.musicLibrary,
        kw: const <String>['export', 'flac', 'lossless', 'audio', 'master'],
        run:
            () => unawaited(
              _quickExportAndDownload(
                ctrl,
                'flac',
                'audio/flac',
                ctrl.exportFlacMaster,
              ),
            ),
      ),
      (
        id: 'action_export_stems_zip',
        title: 'Export Stems Archive (.zip)',
        subtitle: 'All Tracks & Master',
        badge: 'ZIP',
        icon: TonaIcon.equalizer,
        kw: const <String>['export', 'stems', 'zip', 'multitrack', 'tracks'],
        run:
            () => unawaited(
              _quickExportAndDownload(
                ctrl,
                'zip',
                'application/zip',
                () async => (await ctrl.exportStemsZipArchive()).zipBytes,
              ),
            ),
      ),
      (
        id: 'action_export_als',
        title: 'Export Live Set (.als)',
        subtitle: 'DAW Session Interchange',
        badge: 'ALS',
        icon: TonaIcon.layers,
        kw: const <String>['export', 'als', 'live set', 'session', 'daw'],
        run:
            () => unawaited(
              _quickExportAndDownload(
                ctrl,
                'als',
                'application/x-gzip',
                ctrl.exportAbletonAls,
              ),
            ),
      ),
      (
        id: 'action_export_midi',
        title: 'Export MIDI File (.mid)',
        subtitle: 'Standard MIDI Format',
        badge: 'MIDI',
        icon: TonaIcon.piano,
        kw: const <String>['export', 'midi', 'mid', 'smf', 'notes'],
        run:
            () => unawaited(
              _quickExportAndDownload(
                ctrl,
                'mid',
                'audio/midi',
                ctrl.exportMidiSmf,
              ),
            ),
      ),
      (
        id: 'action_export_video',
        title: kIsWeb ? 'Export Video (WebM)' : 'Export Video (MP4)',
        subtitle: 'Full-Duration Audio-Reactive Video',
        badge: 'VIDEO',
        icon: TonaIcon.monitor,
        kw: const <String>[
          'export',
          'video',
          'webm',
          'mp4',
          'shader',
          'visual',
        ],
        run:
            () => unawaited(
              _runGuardedPaletteImportOrVideo(ctrl, 'Video export', () async {
                final stem = StudioExportFileSaver.sanitizeExportFileStem(
                  ctrl.sessionTitle,
                );
                final artifact = await renderStudioShaderVideoArtifact(
                  controller: ctrl,
                  preferredFormat: kIsWeb ? 'webm' : 'mp4',
                  width: TonaVideoExportAspectRatio.landscape16x9.width,
                  height: TonaVideoExportAspectRatio.landscape16x9.height,
                  fps: 30.0,
                  sampleRate: 48000,
                );
                await StudioExportFileSaver.saveOrDownload(
                  filename: '$stem.${artifact.extension}',
                  bytes: artifact.bytes,
                  mimeType: artifact.mimeType,
                  desktopStorageDir: ctrl.bridge.storageDirPath,
                );
              }),
            ),
      ),
      (
        id: 'action_export_gif',
        title: 'Export Animated GIF (.gif)',
        subtitle: 'Full-Duration Audio-Reactive GIF',
        badge: 'GIF',
        icon: TonaIcon.sparkles,
        kw: const <String>['export', 'gif', 'animated', 'visual', 'video'],
        run:
            () => unawaited(
              _quickExportAndDownload(
                ctrl,
                'gif',
                'image/gif',
                () => ctrl.exportVideo(
                  format: 'gif',
                  width: kStudioGifLandscapeWidth,
                  height: kStudioGifLandscapeHeight,
                  fps: kStudioGifExportFps,
                ),
              ),
            ),
      ),
      (
        id: 'action_export_tona_bundle',
        title: 'Export Project Bundle (.tona)',
        subtitle: 'Self-Contained Seekable v3 Bundle',
        badge: 'TONA',
        icon: TonaIcon.archive,
        kw: const <String>['export', 'tona', 'bundle', 'project', 'archive'],
        run:
            () => unawaited(
              _quickExportAndDownload(
                ctrl,
                'tona',
                'application/octet-stream',
                ctrl.exportTonaBundleV3,
              ),
            ),
      ),
      (
        id: 'action_export_project_tree_zip',
        title: 'Export Project Tree (.zip)',
        subtitle: 'Plain-Text main.tona + tracks/*.tona + samples/',
        badge: 'ZIP',
        icon: TonaIcon.folderPresets,
        kw: const <String>[
          'export',
          'tree',
          'folder',
          'tracks',
          'zip',
          'tona-render',
        ],
        run:
            () => unawaited(
              _quickExportAndDownload(
                ctrl,
                'zip',
                'application/zip',
                () async => (await ctrl.exportProjectTreeZip()).zipBytes,
              ),
            ),
      ),
      (
        id: 'action_import_midi_append',
        title: 'Import MIDI Tracks (Append to Project)',
        subtitle: 'Preserves Existing Tracks',
        badge: 'MIDI',
        icon: TonaIcon.piano,
        kw: const <String>[
          'import',
          'midi',
          'mid',
          'append',
          'merge',
          'tracks',
        ],
        run:
            () => unawaited(
              _runGuardedPaletteImportOrVideo(
                ctrl,
                'MIDI import',
                () => ctrl.pickAndImportMidiSmf(
                  mode: StudioMidiImportMode.appendTracks,
                ),
              ),
            ),
      ),
      (
        id: 'action_import_midi_new',
        title: 'Import MIDI File as New Project',
        subtitle: 'Multi-Track Standard MIDI File',
        badge: 'MIDI',
        icon: TonaIcon.musicLibrary,
        kw: const <String>['import', 'midi', 'mid', 'new project', 'open'],
        run:
            () => unawaited(
              _runGuardedPaletteImportOrVideo(
                ctrl,
                'MIDI import',
                () => ctrl.pickAndImportMidiSmf(
                  mode: StudioMidiImportMode.newProject,
                ),
              ),
            ),
      ),
    ];
  }

  List<_PaletteNavEntry> _buildTrackGroupAndConveniencePaletteNavEntries(
    TonaStudioController ctrl,
  ) {
    return <_PaletteNavEntry>[
      if (ctrl.folderBusChildrenMap.isNotEmpty)
        (
          id: 'action_fold_unfold_all_folder_groups',
          title: 'Fold / Unfold All Folder Groups',
          subtitle: 'Track & Mixer Groups',
          badge: 'Groups',
          icon: TonaIcon.layers,
          kw: const <String>[
            'fold',
            'unfold',
            'collapse',
            'expand',
            'folder',
            'group',
            'bus',
          ],
          run: ctrl.toggleFoldAllFolderBuses,
        ),
      if (ctrl.lens.sections.isNotEmpty)
        (
          id: 'action_create_section_variation',
          title: 'Create Section Variation (< #base)',
          subtitle: 'Tonalang Inherited Section',
          badge: 'Section',
          icon: TonaIcon.flag,
          kw: const <String>[
            'section',
            'variation',
            'inherit',
            'clone',
            'arrangement',
            'tonalang',
          ],
          run: ctrl.createSectionVariation,
        ),
    ];
  }
}

extension StudioThemePresetPaletteExt on StudioThemePreset {
  String get subtitle => switch (this) {
    StudioThemePreset.nordicObsidian =>
      'Deep indigo-obsidian dark synth workstation',
    StudioThemePreset.arcadePop =>
      'Playful coral, cyan, gold, mint, and violet',
    _ => description,
  };
}

extension StudioThemeManagerPresetExt on StudioThemeManager {
  void applyPreset(Object preset) {
    if (preset is StudioThemeData) {
      if (preset == preset.mode.themeData) {
        setAccentColor(null);
        setMode(preset.mode);
        return;
      }
      String hexOf(Color c) =>
          '#${c.toARGB32().toRadixString(16).padLeft(8, '0').substring(2).toUpperCase()}';
      applyRustThemeSpec(<String, dynamic>{
        'theme_id': preset.mode.name,
        'background_hex': hexOf(preset.background),
        'surface_hex': hexOf(preset.surface),
        'interactive_surface_hex': hexOf(preset.interactiveSurface),
        'card_hex': hexOf(preset.card),
        'border_hex': hexOf(preset.border),
        'divider_hex': hexOf(preset.divider),
        'primary_text_hex': hexOf(preset.primaryText),
        'secondary_text_hex': hexOf(preset.secondaryText),
        'muted_text_hex': hexOf(preset.mutedText),
        'accent_cyan_hex': hexOf(preset.accentCyan),
        'accent_amber_hex': hexOf(preset.accentAmber),
        'accent_teal_hex': hexOf(preset.accentTeal),
        'accent_lavender_hex': hexOf(preset.accentLavender),
        'accent_rose_hex': hexOf(preset.accentRose),
        'accent_emerald_hex': hexOf(preset.accentEmerald),
        'knob_body_hex': hexOf(preset.knobBody),
        'knob_indicator_hex': hexOf(preset.knobIndicator),
        'fader_track_hex': hexOf(preset.faderTrack),
        'fader_cap_hex': hexOf(preset.faderCap),
        'meter_green_hex': hexOf(preset.meterGreen),
        'meter_yellow_hex': hexOf(preset.meterYellow),
        'meter_red_hex': hexOf(preset.meterRed),
      });
      setAccentColor(preset.accentCyan);
      return;
    }
    if (preset is StudioThemePreset) {
      final mode = switch (preset) {
        StudioThemePreset.arcadePop => StudioThemeMode.arcadePop,
        StudioThemePreset.abletonLight => StudioThemeMode.abletonLight,
        StudioThemePreset.abletonDark => StudioThemeMode.abletonDark,
        StudioThemePreset.cyberpunkSynthwave =>
          StudioThemeMode.cyberpunkSynthwave,
        StudioThemePreset.studioVintage => StudioThemeMode.studioVintage,
        StudioThemePreset.nordicObsidian => StudioThemeMode.nordicObsidian,
      };
      setMode(mode);
    }
  }
}
