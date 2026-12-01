import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../../core/widgets/tona_scroll_behavior.dart';
import '../preferences/studio_export_file_saver.dart';
import '../preferences/theme_manager.dart';

/// Shows the canonical multi-file project tree (`main.tona`, `tracks/<id>.tona`,
/// `project.json`, `samples/*`) derived by Rust's `explode_into_lane_files`, with
/// read-only source preview, copyable `tona-render` command, and 1-click ZIP export.
Future<void> showProjectFileTreeDialog(
  BuildContext context, {
  required TonaStudioController controller,
}) => showDialog<void>(
  context: context,
  builder:
      (BuildContext dialogContext) =>
          _ProjectFileTreeDialog(controller: controller),
);

class _ProjectFileTreeDialog extends StatefulWidget {
  const _ProjectFileTreeDialog({required this.controller});

  final TonaStudioController controller;

  @override
  State<_ProjectFileTreeDialog> createState() => _ProjectFileTreeDialogState();
}

class _ProjectFileTreeDialogState extends State<_ProjectFileTreeDialog> {
  static const String _kMainFile = 'main.tona';
  static const String _kManifestFile = 'project.json';
  static const double _kSidebarWidth = 220.0;

  TonaProjectTreeSnapshot? _snapshot;
  String? _errorText;
  String? _statusText;
  String _selectedPath = _kMainFile;
  bool _isExporting = false;

  @override
  void initState() {
    super.initState();
    _loadSnapshot();
  }

  Future<void> _loadSnapshot() async {
    try {
      final snap = await widget.controller.fetchProjectTreeSnapshot();
      if (!mounted) return;
      setState(() {
        _snapshot = snap;
        _errorText = null;
        _selectedPath = _kMainFile;
      });
    } on Object catch (err) {
      if (!mounted) return;
      setState(() => _errorText = err.toString());
    }
  }

  String _contentForSelected(TonaProjectTreeSnapshot snap) {
    if (_selectedPath == _kMainFile) return snap.mainSource;
    if (_selectedPath == _kManifestFile) return snap.manifestJson;
    final trackSrc = snap.trackFiles[_selectedPath];
    if (trackSrc != null) return trackSrc;
    return '// Binary audio sample bundled at:\n// ${snap.rootDirName}/$_selectedPath\n';
  }

  Future<void> _copyText(String text, String confirmation) async {
    await Clipboard.setData(ClipboardData(text: text));
    if (!mounted) return;
    setState(() => _statusText = confirmation);
  }

  Future<void> _exportZip() async {
    if (_isExporting) return;
    setState(() {
      _isExporting = true;
      _errorText = null;
    });
    try {
      final res = await widget.controller.exportProjectTreeZip();
      final filename = '${res.rootDirName}.zip';
      await StudioExportFileSaver.saveOrDownload(
        filename: filename,
        bytes: res.zipBytes,
        mimeType: 'application/zip',
      );
      if (!mounted) return;
      setState(
        () =>
            _statusText =
                'Saved $filename (${res.entryNames.length} files · tona-render $filename)',
      );
    } on Object catch (err) {
      if (!mounted) return;
      setState(() => _errorText = err.toString());
    } finally {
      if (mounted) setState(() => _isExporting = false);
    }
  }

  TextStyle _mono(
    Color color, {
    double size = 11.0,
    FontWeight weight = FontWeight.w500,
    double height = 1.35,
  }) => TextStyle(
    fontFamily: AppConstants.monoFontFamily,
    fontSize: size,
    fontWeight: weight,
    height: height,
    color: color,
    fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
  );

  @override
  Widget build(BuildContext context) {
    final theme = StudioThemeScope.resolveEffective(
      context,
      explicit: widget.controller.themeManager.theme,
    );
    final isLight =
        theme.mode == StudioThemeMode.abletonLight ||
        theme.background.computeLuminance() > 0.45;
    final accent = isLight ? const Color(0xFF0369A1) : theme.accentCyan;
    final snap = _snapshot;
    final slug = snap?.rootDirName ?? 'tona_project';
    final renderCmd = 'tona-render $slug.zip -o $slug.wav';

    return Dialog(
      key: const Key('project_file_tree_dialog'),
      backgroundColor: theme.card,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(10.0),
        side: BorderSide(color: theme.divider, width: 0.8),
      ),
      insetPadding: const EdgeInsets.all(24.0),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 860.0, maxHeight: 580.0),
        child: Padding(
          padding: const EdgeInsets.all(16.0),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Row(
                children: <Widget>[
                  TonaSvgIcon(
                    TonaIcon.folderPresets,
                    size: 16.0,
                    color: accent,
                  ),
                  const SizedBox(width: 8.0),
                  Expanded(
                    child: Text(
                      'Project File Tree · $slug/',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: _mono(
                        theme.primaryText,
                        size: 13.0,
                        weight: FontWeight.w700,
                      ),
                    ),
                  ),
                  if (snap != null)
                    Text(
                      '${snap.trackFiles.length} tracks · ${snap.samplePaths.length} samples',
                      style: _mono(theme.secondaryText, size: 10.5),
                    ),
                  const SizedBox(width: 10.0),
                  InkWell(
                    key: const Key('project_file_tree_close_btn'),
                    onTap: () => Navigator.of(context).pop(),
                    borderRadius: BorderRadius.circular(5.0),
                    child: Padding(
                      padding: const EdgeInsets.all(4.0),
                      child: TonaSvgIcon(
                        TonaIcon.close,
                        size: 14.0,
                        color: theme.secondaryText,
                      ),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 12.0),
              Expanded(
                child:
                    snap == null
                        ? Center(
                          child: Text(
                            _errorText ?? 'Building canonical project tree…',
                            style: _mono(
                              _errorText != null
                                  ? AppConstants.statusError
                                  : theme.secondaryText,
                            ),
                          ),
                        )
                        : Row(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: <Widget>[
                            SizedBox(
                              width: _kSidebarWidth,
                              child: Container(
                                decoration: BoxDecoration(
                                  color: theme.surface,
                                  borderRadius: BorderRadius.circular(5.0),
                                ),
                                padding: const EdgeInsets.symmetric(
                                  vertical: 6.0,
                                ),
                                child: TonaNoScrollbar(
                                  child: ListView(
                                    children: _buildTreeRows(
                                      snap,
                                      theme,
                                      accent,
                                    ),
                                  ),
                                ),
                              ),
                            ),
                            const SizedBox(width: 10.0),
                            Expanded(
                              child: Container(
                                decoration: BoxDecoration(
                                  color: theme.background,
                                  borderRadius: BorderRadius.circular(5.0),
                                ),
                                padding: const EdgeInsets.all(12.0),
                                child: Column(
                                  crossAxisAlignment:
                                      CrossAxisAlignment.stretch,
                                  children: <Widget>[
                                    Row(
                                      children: <Widget>[
                                        Expanded(
                                          child: Text(
                                            '${snap.rootDirName}/$_selectedPath',
                                            maxLines: 1,
                                            overflow: TextOverflow.ellipsis,
                                            style: _mono(
                                              accent,
                                              size: 10.5,
                                              weight: FontWeight.w600,
                                            ),
                                          ),
                                        ),
                                        InkWell(
                                          key: const Key(
                                            'project_file_tree_copy_file_btn',
                                          ),
                                          onTap:
                                              () => _copyText(
                                                _contentForSelected(snap),
                                                'Copied $_selectedPath',
                                              ),
                                          borderRadius: BorderRadius.circular(
                                            5.0,
                                          ),
                                          child: Padding(
                                            padding: const EdgeInsets.symmetric(
                                              horizontal: 6.0,
                                              vertical: 3.0,
                                            ),
                                            child: Row(
                                              mainAxisSize: MainAxisSize.min,
                                              children: <Widget>[
                                                TonaSvgIcon(
                                                  TonaIcon.copy,
                                                  size: 11.0,
                                                  color: theme.secondaryText,
                                                ),
                                                const SizedBox(width: 4.0),
                                                Text(
                                                  'Copy',
                                                  style: _mono(
                                                    theme.secondaryText,
                                                    size: 10.0,
                                                  ),
                                                ),
                                              ],
                                            ),
                                          ),
                                        ),
                                      ],
                                    ),
                                    const SizedBox(height: 8.0),
                                    Expanded(
                                      child: TonaNoScrollbar(
                                        child: SingleChildScrollView(
                                          child: SelectableText(
                                            _contentForSelected(snap),
                                            key: const Key(
                                              'project_file_tree_preview_text',
                                            ),
                                            style: _mono(
                                              theme.primaryText,
                                              size: 11.0,
                                              height: 1.42,
                                            ),
                                          ),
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
              const SizedBox(height: 12.0),
              Row(
                children: <Widget>[
                  Expanded(
                    child: InkWell(
                      key: const Key('project_file_tree_copy_cmd_btn'),
                      onTap:
                          () => _copyText(
                            renderCmd,
                            'Copied CLI command: $renderCmd',
                          ),
                      borderRadius: BorderRadius.circular(5.0),
                      child: Container(
                        height: 30.0,
                        padding: const EdgeInsets.symmetric(horizontal: 10.0),
                        decoration: BoxDecoration(
                          color: theme.surface,
                          borderRadius: BorderRadius.circular(5.0),
                        ),
                        alignment: Alignment.centerLeft,
                        child: Row(
                          children: <Widget>[
                            Expanded(
                              child: Text(
                                renderCmd,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: _mono(theme.secondaryText, size: 10.5),
                              ),
                            ),
                            const SizedBox(width: 6.0),
                            TonaSvgIcon(
                              TonaIcon.copy,
                              size: 11.5,
                              color: theme.secondaryText,
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(width: 10.0),
                  InkWell(
                    key: const Key('project_file_tree_export_zip_btn'),
                    onTap: _isExporting ? null : _exportZip,
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      height: 30.0,
                      padding: const EdgeInsets.symmetric(horizontal: 12.0),
                      decoration: BoxDecoration(
                        color: accent,
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      alignment: Alignment.center,
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          const TonaSvgIcon(
                            TonaIcon.download,
                            size: 12.0,
                            color: Color(0xFF0F172A),
                          ),
                          const SizedBox(width: 6.0),
                          Text(
                            _isExporting ? 'Exporting…' : 'Export Tree (.zip)',
                            style: _mono(
                              const Color(0xFF0F172A),
                              size: 11.0,
                              weight: FontWeight.w700,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ],
              ),
              if (_statusText != null || _errorText != null) ...<Widget>[
                const SizedBox(height: 8.0),
                Text(
                  _errorText ?? _statusText ?? '',
                  key: const Key('project_file_tree_status_text'),
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: _mono(
                    _errorText != null
                        ? AppConstants.statusError
                        : AppConstants.statusGreen,
                    size: 10.5,
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }

  List<Widget> _buildTreeRows(
    TonaProjectTreeSnapshot snap,
    StudioThemeData theme,
    Color accent,
  ) {
    Widget entryRow(
      String path,
      String label, {
      required TonaIcon icon,
      double indent = 8.0,
    }) {
      final selected = _selectedPath == path;
      return InkWell(
        key: Key('project_tree_entry_$path'),
        onTap: () => setState(() => _selectedPath = path),
        child: Container(
          height: 26.0,
          padding: EdgeInsets.only(left: indent, right: 8.0),
          color: selected ? accent.withValues(alpha: 0.16) : Colors.transparent,
          child: Row(
            children: <Widget>[
              TonaSvgIcon(
                icon,
                size: 12.0,
                color: selected ? accent : theme.secondaryText,
              ),
              const SizedBox(width: 6.0),
              Expanded(
                child: Text(
                  label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: _mono(
                    selected ? theme.primaryText : theme.secondaryText,
                    size: 10.8,
                    weight: selected ? FontWeight.w700 : FontWeight.w500,
                  ),
                ),
              ),
            ],
          ),
        ),
      );
    }

    Widget folderHeader(String name) => Padding(
      padding: const EdgeInsets.fromLTRB(10.0, 8.0, 8.0, 2.0),
      child: Text(
        name,
        style: _mono(
          theme.secondaryText.withValues(alpha: 0.8),
          size: 10.0,
          weight: FontWeight.w700,
        ),
      ),
    );

    final rows = <Widget>[
      entryRow(_kMainFile, _kMainFile, icon: TonaIcon.code),
      entryRow(_kManifestFile, _kManifestFile, icon: TonaIcon.layers),
    ];
    if (snap.trackFiles.isNotEmpty) {
      rows.add(folderHeader('tracks/'));
      for (final relPath in snap.trackFiles.keys) {
        final shortName =
            relPath.startsWith('tracks/')
                ? relPath.substring('tracks/'.length)
                : relPath;
        rows.add(
          entryRow(
            relPath,
            shortName,
            icon: TonaIcon.musicLibrary,
            indent: 20.0,
          ),
        );
      }
    }
    if (snap.samplePaths.isNotEmpty) {
      rows.add(folderHeader('samples/'));
      for (final relPath in snap.samplePaths) {
        final shortName =
            relPath.startsWith('samples/')
                ? relPath.substring('samples/'.length)
                : relPath;
        rows.add(
          entryRow(relPath, shortName, icon: TonaIcon.waveform, indent: 20.0),
        );
      }
    }
    return rows;
  }
}
