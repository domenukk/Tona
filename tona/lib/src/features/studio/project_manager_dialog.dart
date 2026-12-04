import 'dart:async' show unawaited;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart' show LogicalKeyboardKey;

import '../../core/bridge/tona_studio_controller.dart';
import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../../core/models/studio_preferences_models.dart'
    show StudioTextInputRegion;
import '../../core/widgets/tona_zero_latency_tap.dart';
import '../export/export_studio_modal.dart';
import '../preferences/studio_export_file_saver.dart';
import '../preferences/theme_manager.dart';

/// Durable Multi-Project Manager dialog supporting New, Open/Switch, Save As,
/// Rename, Delete (with confirmation), and Import `.tona` / `.als` (`M39.9`, `M41.5`).
class ProjectManagerDialog extends StatefulWidget {
  const ProjectManagerDialog({
    super.key,
    required this.controller,
    this.initialRenameActive = false,
    this.importBundleFileProvider,
  });

  final TonaStudioController controller;
  final bool initialRenameActive;
  final Future<PickedStudioFile?> Function()? importBundleFileProvider;

  /// Shows the full Multi-Project Manager modal dialog.
  static Future<void> show(
    BuildContext context,
    TonaStudioController controller, {
    bool initialRenameActive = false,
  }) {
    final nav = Navigator.maybeOf(context);
    if (nav == null) return Future<void>.value();
    final scoped = StudioThemeScope.maybeOf(context);
    final studioTheme = scoped?.theme ?? controller.themeManager.theme;
    final themeManager = scoped?.themeManager ?? controller.themeManager;
    return showDialog<void>(
      context: context,
      barrierDismissible: true,
      builder:
          (BuildContext ctx) => StudioThemeScope(
            theme: studioTheme,
            themeManager: themeManager,
            child: ProjectManagerDialog(
              controller: controller,
              initialRenameActive: initialRenameActive,
            ),
          ),
    );
  }

  /// Shows a compact safe inline rename dialog for the active project (never overwrites song source).
  static Future<void> showRenameDialog(
    BuildContext context,
    TonaStudioController controller,
  ) {
    final nav = Navigator.maybeOf(context);
    if (nav == null) return Future<void>.value();
    final scoped = StudioThemeScope.maybeOf(context);
    final studioTheme = scoped?.theme ?? controller.themeManager.theme;
    final themeManager = scoped?.themeManager ?? controller.themeManager;
    return showDialog<void>(
      context: context,
      barrierDismissible: true,
      builder:
          (BuildContext ctx) => StudioThemeScope(
            theme: studioTheme,
            themeManager: themeManager,
            child: _RenameActiveProjectDialog(controller: controller),
          ),
    );
  }

  @override
  State<ProjectManagerDialog> createState() => _ProjectManagerDialogState();
}

class _ProjectManagerDialogState extends State<ProjectManagerDialog> {
  final TextEditingController _titleFieldController = TextEditingController();
  bool _showSaveAsField = false;
  String? _renamingProjectId;
  String? _confirmDeleteProjectId;
  String? _statusMessage;
  bool _isBusy = false;
  StudioMidiImportMode _midiImportMode = StudioMidiImportMode.appendTracks;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) {
        unawaited(widget.controller.refreshSavedProjects());
      }
    });
    if (widget.initialRenameActive) {
      _renamingProjectId = widget.controller.activeProjectId;
      _titleFieldController.text = widget.controller.sessionTitle;
    }
  }

  @override
  void dispose() {
    _titleFieldController.dispose();
    super.dispose();
  }

  StudioThemeData _resolveTheme(BuildContext context) =>
      StudioThemeScope.resolveEffective(
        context,
        fallbackPreset: widget.controller.preferences.theme.themePreset,
        explicit: widget.controller.themeManager.theme,
      );

  Future<void> _handleNewProject() async {
    setState(() {
      _isBusy = true;
      _statusMessage = null;
      _confirmDeleteProjectId = null;
      _renamingProjectId = null;
      _showSaveAsField = false;
    });
    try {
      final created = await widget.controller.createNewProject();
      if (mounted) {
        setState(() => _statusMessage = 'Created "${created.title}"');
      }
    } finally {
      if (mounted) setState(() => _isBusy = false);
    }
  }

  Future<void> _handleSaveAsCommit() async {
    final nextTitle = _titleFieldController.text.trim();
    if (nextTitle.isEmpty) return;
    setState(() {
      _isBusy = true;
      _statusMessage = null;
    });
    try {
      final saved = await widget.controller.saveProjectAs(nextTitle);
      if (mounted) {
        setState(() {
          _showSaveAsField = false;
          _titleFieldController.clear();
          _statusMessage = 'Saved copy "${saved.title}"';
        });
      }
    } finally {
      if (mounted) setState(() => _isBusy = false);
    }
  }

  Future<void> _handleRenameCommit() async {
    final targetId = _renamingProjectId;
    final nextTitle = _titleFieldController.text.trim();
    if (targetId == null || nextTitle.isEmpty) return;
    setState(() {
      _isBusy = true;
      _statusMessage = null;
    });
    try {
      final renamed = await widget.controller.renameProject(
        nextTitle,
        projectId: targetId,
      );
      if (mounted) {
        setState(() {
          _renamingProjectId = null;
          _titleFieldController.clear();
          _statusMessage = 'Renamed to "${renamed.title}"';
        });
      }
    } finally {
      if (mounted) setState(() => _isBusy = false);
    }
  }

  Future<void> _handleSwitchProject(String projectId) async {
    if (_isBusy) return;
    setState(() {
      _isBusy = true;
      _statusMessage = null;
      _confirmDeleteProjectId = null;
    });
    try {
      final opened = await widget.controller.switchToProject(projectId);
      if (mounted && opened != null) {
        setState(() => _statusMessage = 'Switched to "${opened.title}"');
      }
    } finally {
      if (mounted) setState(() => _isBusy = false);
    }
  }

  Future<void> _handleConfirmDelete(String projectId) async {
    setState(() {
      _isBusy = true;
      _statusMessage = null;
    });
    try {
      await widget.controller.deleteProject(projectId);
      if (mounted) {
        setState(() {
          _confirmDeleteProjectId = null;
          _statusMessage = 'Project deleted';
        });
      }
    } finally {
      if (mounted) setState(() => _isBusy = false);
    }
  }

  Future<void> _handleImportVs() async {
    setState(() {
      _isBusy = true;
      _statusMessage = null;
    });
    try {
      final imported = await widget.controller.importTonaFile(
        openAsNewProject: true,
      );
      if (mounted) {
        setState(
          () =>
              _statusMessage =
                  imported != null
                      ? 'Imported "${imported.title}"'
                      : 'Import cancelled',
        );
      }
    } on Object catch (err) {
      if (mounted) {
        setState(() => _statusMessage = 'Import failed: $err');
      }
    } finally {
      if (mounted) setState(() => _isBusy = false);
    }
  }

  Future<void> _handleImportMidi() async {
    setState(() {
      _isBusy = true;
      _statusMessage = null;
    });
    try {
      final ok = await widget.controller.pickAndImportMidiSmf(
        mode: _midiImportMode,
      );
      if (mounted) {
        setState(
          () =>
              _statusMessage =
                  ok
                      ? (_midiImportMode == StudioMidiImportMode.appendTracks
                          ? 'Appended MIDI tracks'
                          : 'Imported MIDI project')
                      : 'MIDI import cancelled',
        );
      }
    } on Object catch (err) {
      if (mounted) {
        setState(() => _statusMessage = 'MIDI import failed: $err');
      }
    } finally {
      if (mounted) setState(() => _isBusy = false);
    }
  }

  Future<void> _handleImportProjectBundle() async {
    setState(() {
      _isBusy = true;
      _statusMessage = null;
    });
    try {
      final provider = widget.importBundleFileProvider;
      final picked =
          provider != null
              ? await provider()
              : await StudioExportFileSaver.pickFileWithMetadata(
                accept: '.tona,.vibe,.als,.zip',
              );
      if (picked == null || picked.bytes.isEmpty) {
        if (mounted) {
          setState(() => _statusMessage = 'Bundle import cancelled');
        }
        return;
      }
      final lowerName = picked.name.trim().toLowerCase();
      final isAls = lowerName.endsWith('.als');
      final isZip = lowerName.endsWith('.zip');
      late final bool ok;
      late final String successLabel;
      if (isAls) {
        ok = await widget.controller.importAbletonAls(picked.bytes);
        successLabel = 'Imported Live Set (.als)';
      } else if (isZip) {
        ok = await widget.controller.importProjectTreeZip(picked.bytes);
        successLabel = 'Imported Project Tree (.zip)';
      } else if (isBinaryTonaBundleBytes(picked.bytes)) {
        ok = await widget.controller.importTonaBundleV3(picked.bytes);
        successLabel = 'Imported .tona Bundle';
      } else {
        final scriptText = tryDecodePlainTonaScript(picked.bytes);
        final imported =
            scriptText != null
                ? await widget.controller.importTonaFile(
                  sourceCode: scriptText,
                  fileName: picked.name,
                  openAsNewProject: true,
                )
                : null;
        ok = imported != null;
        successLabel = 'Imported .tona Script';
      }
      await widget.controller.refreshSavedProjects();
      if (mounted) {
        setState(
          () =>
              _statusMessage =
                  ok ? successLabel : 'Failed to import project bundle',
        );
      }
    } on Object catch (err) {
      if (mounted) {
        setState(() => _statusMessage = 'Bundle import failed: $err');
      }
    } finally {
      if (mounted) setState(() => _isBusy = false);
    }
  }

  Future<void> _handleOpenExportStudio(BuildContext context) async {
    final nav = Navigator.maybeOf(context);
    if (nav == null) return;
    final rootCtx = nav.context;
    nav.pop();
    if (rootCtx.mounted) {
      await ExportStudioModal.show(rootCtx, widget.controller);
    }
  }

  Widget _buildToolbarAction({
    required Key key,
    required TonaIcon icon,
    required String label,
    required StudioThemeData studioTheme,
    required VoidCallback? onTap,
    bool highlighted = false,
  }) {
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final accent = isLight ? const Color(0xFF075985) : studioTheme.accentCyan;
    final textColor = highlighted ? accent : studioTheme.primaryText;
    final iconColor = highlighted ? accent : studioTheme.secondaryText;
    return TonaZeroLatencyTap(
      key: key,
      onTap: onTap,
      borderRadius: BorderRadius.circular(5.0),
      child: Container(
        height: 30.0,
        padding: const EdgeInsets.symmetric(horizontal: 10.0),
        decoration: BoxDecoration(
          color:
              highlighted ? accent.withValues(alpha: 0.14) : studioTheme.card,
          borderRadius: BorderRadius.circular(5.0),
        ),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            TonaSvgIcon(
              icon,
              size: 13.0,
              color: iconColor,
              excludeSemantics: true,
            ),
            const SizedBox(width: 6.0),
            Text(
              label,
              style: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 11.0,
                height: 1.0,
                fontWeight: FontWeight.w600,
                color: textColor,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
            ),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: widget.controller,
      builder: (BuildContext context, _) {
        final studioTheme = _resolveTheme(context);
        final isLight =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final accent =
            isLight ? const Color(0xFF075985) : studioTheme.accentCyan;
        final danger =
            isLight ? const Color(0xFFB91C1C) : AppConstants.statusError;
        final projects = widget.controller.savedProjects;

        void dismissDialog() {
          Navigator.maybeOf(context)?.maybePop();
        }

        return CallbackShortcuts(
          bindings: <ShortcutActivator, VoidCallback>{
            const SingleActivator(LogicalKeyboardKey.escape): dismissDialog,
          },
          child: Actions(
            actions: <Type, Action<Intent>>{
              DismissIntent: CallbackAction<DismissIntent>(
                onInvoke: (_) {
                  dismissDialog();
                  return null;
                },
              ),
            },
            child: FocusTraversalGroup(
              policy: WidgetOrderTraversalPolicy(),
              child: Focus(
                autofocus: !widget.initialRenameActive,
                skipTraversal: true,
                child: Dialog(
                  key: const Key('project_manager_dialog'),
                  backgroundColor: studioTheme.surface,
                  surfaceTintColor: Colors.transparent,
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(10.0),
                    side: const BorderSide(
                      color: Colors.transparent,
                      width: 0.8,
                    ),
                  ),
                  child: ConstrainedBox(
                    constraints: const BoxConstraints(
                      maxWidth: 620.0,
                      maxHeight: 540.0,
                    ),
                    child: Padding(
                      padding: const EdgeInsets.all(16.0),
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: <Widget>[
                          Row(
                            children: <Widget>[
                              TonaSvgIcon(
                                TonaIcon.folderPresets,
                                size: 16.0,
                                color: studioTheme.secondaryText,
                              ),
                              const SizedBox(width: 8.0),
                              Expanded(
                                child: Text(
                                  'Projects',
                                  style: TextStyle(
                                    fontFamily: AppConstants.monoFontFamily,
                                    fontSize: 13.5,
                                    fontWeight: FontWeight.w700,
                                    color: studioTheme.primaryText,
                                    fontFeatures: const <FontFeature>[
                                      FontFeature.tabularFigures(),
                                    ],
                                  ),
                                ),
                              ),
                              TonaZeroLatencyTap(
                                key: const Key('project_manager_close_btn'),
                                semanticLabel: 'Close Projects',
                                onTap: dismissDialog,
                                borderRadius: BorderRadius.circular(5.0),
                                child: Container(
                                  width: 28.0,
                                  height: 28.0,
                                  alignment: Alignment.center,
                                  child: TonaSvgIcon(
                                    TonaIcon.close,
                                    size: 14.0,
                                    color: studioTheme.secondaryText,
                                  ),
                                ),
                              ),
                            ],
                          ),
                          const SizedBox(height: 10.0),
                          Wrap(
                            spacing: 8.0,
                            runSpacing: 6.0,
                            children: <Widget>[
                              _buildToolbarAction(
                                key: const Key('project_manager_new_btn'),
                                icon: TonaIcon.add,
                                label: 'New Project',
                                studioTheme: studioTheme,
                                onTap: _isBusy ? null : _handleNewProject,
                              ),
                              _buildToolbarAction(
                                key: const Key('project_manager_save_as_btn'),
                                icon: TonaIcon.copy,
                                label: 'Save As',
                                highlighted: _showSaveAsField,
                                studioTheme: studioTheme,
                                onTap:
                                    _isBusy
                                        ? null
                                        : () => setState(() {
                                          _showSaveAsField = !_showSaveAsField;
                                          _renamingProjectId = null;
                                          _confirmDeleteProjectId = null;
                                          _titleFieldController.text =
                                              '${widget.controller.sessionTitle} Copy';
                                        }),
                              ),
                              _buildToolbarAction(
                                key: const Key('project_manager_import_vs_btn'),
                                icon: TonaIcon.code,
                                label: 'Import .tona',
                                studioTheme: studioTheme,
                                onTap: _isBusy ? null : _handleImportVs,
                              ),
                              _buildToolbarAction(
                                key: const Key(
                                  'project_manager_import_bundle_btn',
                                ),
                                icon: TonaIcon.archive,
                                label: 'Import .vibe / .als',
                                studioTheme: studioTheme,
                                onTap:
                                    _isBusy ? null : _handleImportProjectBundle,
                              ),
                              _buildToolbarAction(
                                key: const Key(
                                  'project_manager_import_midi_btn',
                                ),
                                icon: TonaIcon.piano,
                                label: 'Import .mid',
                                studioTheme: studioTheme,
                                onTap: _isBusy ? null : _handleImportMidi,
                              ),
                              _buildToolbarAction(
                                key: const Key('project_manager_midi_mode_btn'),
                                icon: TonaIcon.layers,
                                label:
                                    _midiImportMode ==
                                            StudioMidiImportMode.appendTracks
                                        ? 'Mode: Append'
                                        : 'Mode: New',
                                highlighted:
                                    _midiImportMode ==
                                    StudioMidiImportMode.appendTracks,
                                studioTheme: studioTheme,
                                onTap:
                                    _isBusy
                                        ? null
                                        : () => setState(
                                          () =>
                                              _midiImportMode =
                                                  _midiImportMode ==
                                                          StudioMidiImportMode
                                                              .appendTracks
                                                      ? StudioMidiImportMode
                                                          .newProject
                                                      : StudioMidiImportMode
                                                          .appendTracks,
                                        ),
                              ),
                              _buildToolbarAction(
                                key: const Key('project_manager_export_btn'),
                                icon: TonaIcon.download,
                                label: 'Export...',
                                studioTheme: studioTheme,
                                onTap:
                                    _isBusy
                                        ? null
                                        : () => unawaited(
                                          _handleOpenExportStudio(context),
                                        ),
                              ),
                            ],
                          ),
                          if (_showSaveAsField ||
                              _renamingProjectId != null) ...<Widget>[
                            const SizedBox(height: 10.0),
                            Row(
                              children: <Widget>[
                                Expanded(
                                  child: StudioTextInputRegion(
                                    child: TextField(
                                      key: Key(
                                        _showSaveAsField
                                            ? 'project_manager_save_as_input'
                                            : 'project_manager_rename_input',
                                      ),
                                      controller: _titleFieldController,
                                      autofocus: true,
                                      style: TextStyle(
                                        fontFamily: AppConstants.monoFontFamily,
                                        fontSize: 12.0,
                                        color: studioTheme.primaryText,
                                        fontFeatures: const <FontFeature>[
                                          FontFeature.tabularFigures(),
                                        ],
                                      ),
                                      decoration: InputDecoration(
                                        isDense: true,
                                        hintText:
                                            _showSaveAsField
                                                ? 'New project copy title...'
                                                : 'Rename project...',
                                        hintStyle: TextStyle(
                                          fontSize: 11.5,
                                          color: studioTheme.secondaryText,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                        ),
                                        filled: true,
                                        fillColor: studioTheme.card,
                                        contentPadding:
                                            const EdgeInsets.symmetric(
                                              horizontal: 10.0,
                                              vertical: 8.0,
                                            ),
                                        border: OutlineInputBorder(
                                          borderRadius: BorderRadius.circular(
                                            5.0,
                                          ),
                                          borderSide: BorderSide.none,
                                        ),
                                        enabledBorder: OutlineInputBorder(
                                          borderRadius: BorderRadius.circular(
                                            5.0,
                                          ),
                                          borderSide: BorderSide.none,
                                        ),
                                        focusedBorder: OutlineInputBorder(
                                          borderRadius: BorderRadius.circular(
                                            5.0,
                                          ),
                                          borderSide: BorderSide(
                                            color: accent,
                                            width: 0.8,
                                          ),
                                        ),
                                      ),
                                      onSubmitted:
                                          (_) =>
                                              _showSaveAsField
                                                  ? _handleSaveAsCommit()
                                                  : _handleRenameCommit(),
                                    ),
                                  ),
                                ),
                                const SizedBox(width: 8.0),
                                _buildToolbarAction(
                                  key: Key(
                                    _showSaveAsField
                                        ? 'project_manager_save_as_confirm_btn'
                                        : 'project_manager_rename_confirm_btn',
                                  ),
                                  icon: TonaIcon.check,
                                  label:
                                      _showSaveAsField ? 'Save Copy' : 'Rename',
                                  highlighted: true,
                                  studioTheme: studioTheme,
                                  onTap:
                                      _isBusy
                                          ? null
                                          : (_showSaveAsField
                                              ? _handleSaveAsCommit
                                              : _handleRenameCommit),
                                ),
                              ],
                            ),
                          ],
                          if (_statusMessage != null) ...<Widget>[
                            const SizedBox(height: 8.0),
                            Text(
                              _statusMessage!,
                              key: const Key('project_manager_status_text'),
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.5,
                                color: accent,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                              ),
                            ),
                          ],
                          const SizedBox(height: 10.0),
                          Divider(color: studioTheme.divider, height: 1.0),
                          const SizedBox(height: 6.0),
                          Flexible(
                            child: ListView.separated(
                              shrinkWrap: true,
                              itemCount: projects.length,
                              separatorBuilder:
                                  (_, _) => const SizedBox(height: 4.0),
                              itemBuilder: (BuildContext context, int idx) {
                                final project = projects[idx];
                                final isDeleting =
                                    _confirmDeleteProjectId ==
                                    project.projectId;
                                return Container(
                                  key: Key(
                                    'project_manager_row_${project.projectId}',
                                  ),
                                  padding: const EdgeInsets.symmetric(
                                    horizontal: 10.0,
                                    vertical: 8.0,
                                  ),
                                  decoration: BoxDecoration(
                                    color:
                                        project.isActive
                                            ? studioTheme.interactiveSurface
                                            : Colors.transparent,
                                    borderRadius: BorderRadius.circular(5.0),
                                    border:
                                        project.isActive
                                            ? Border.all(
                                              color: accent.withValues(
                                                alpha: 0.45,
                                              ),
                                              width: 0.8,
                                            )
                                            : null,
                                  ),
                                  child: Row(
                                    children: <Widget>[
                                      Expanded(
                                        child: TonaZeroLatencyTap(
                                          key: Key(
                                            'project_manager_open_${project.projectId}',
                                          ),
                                          behavior: HitTestBehavior.opaque,
                                          onTap:
                                              project.isActive
                                                  ? null
                                                  : () => _handleSwitchProject(
                                                    project.projectId,
                                                  ),
                                          child: Container(
                                            width: double.infinity,
                                            color: Colors.transparent,
                                            child: Column(
                                              crossAxisAlignment:
                                                  CrossAxisAlignment.start,
                                              children: <Widget>[
                                                Row(
                                                  children: <Widget>[
                                                    Flexible(
                                                      child: Text(
                                                        project.title,
                                                        overflow:
                                                            TextOverflow
                                                                .ellipsis,
                                                        style: TextStyle(
                                                          fontFamily:
                                                              AppConstants
                                                                  .monoFontFamily,
                                                          fontSize: 12.0,
                                                          fontWeight:
                                                              FontWeight.w700,
                                                          fontFeatures: const <
                                                            FontFeature
                                                          >[
                                                            FontFeature.tabularFigures(),
                                                          ],
                                                          color:
                                                              project.isActive
                                                                  ? accent
                                                                  : studioTheme
                                                                      .primaryText,
                                                        ),
                                                      ),
                                                    ),
                                                    if (project
                                                        .isActive) ...<Widget>[
                                                      const SizedBox(
                                                        width: 6.0,
                                                      ),
                                                      Text(
                                                        'ACTIVE',
                                                        style: TextStyle(
                                                          fontFamily:
                                                              AppConstants
                                                                  .monoFontFamily,
                                                          fontSize: 10.0,
                                                          fontWeight:
                                                              FontWeight.w700,
                                                          color: accent,
                                                          fontFeatures: const <
                                                            FontFeature
                                                          >[
                                                            FontFeature.tabularFigures(),
                                                          ],
                                                        ),
                                                      ),
                                                    ],
                                                  ],
                                                ),
                                                const SizedBox(height: 3.0),
                                                Text(
                                                  '${project.bpm.toStringAsFixed(0)} BPM · ${project.formatRelativeUpdatedTime()}',
                                                  style: TextStyle(
                                                    fontFamily:
                                                        AppConstants
                                                            .monoFontFamily,
                                                    fontSize: 10.5,
                                                    color:
                                                        studioTheme
                                                            .secondaryText,
                                                    fontFeatures: const <
                                                      FontFeature
                                                    >[
                                                      FontFeature.tabularFigures(),
                                                    ],
                                                  ),
                                                ),
                                              ],
                                            ),
                                          ),
                                        ),
                                      ),
                                      if (isDeleting) ...<Widget>[
                                        TonaZeroLatencyTap(
                                          key: const Key(
                                            'project_manager_confirm_delete_btn',
                                          ),
                                          onTap:
                                              _isBusy
                                                  ? null
                                                  : () => _handleConfirmDelete(
                                                    project.projectId,
                                                  ),
                                          child: Padding(
                                            padding: const EdgeInsets.symmetric(
                                              horizontal: 8.0,
                                              vertical: 4.0,
                                            ),
                                            child: Text(
                                              'Confirm Delete',
                                              style: TextStyle(
                                                fontFamily:
                                                    AppConstants.monoFontFamily,
                                                fontSize: 10.5,
                                                fontWeight: FontWeight.w700,
                                                color: danger,
                                                fontFeatures: const <
                                                  FontFeature
                                                >[FontFeature.tabularFigures()],
                                              ),
                                            ),
                                          ),
                                        ),
                                        TonaZeroLatencyTap(
                                          key: const Key(
                                            'project_manager_cancel_delete_btn',
                                          ),
                                          onTap:
                                              () => setState(
                                                () =>
                                                    _confirmDeleteProjectId =
                                                        null,
                                              ),
                                          child: Padding(
                                            padding: const EdgeInsets.symmetric(
                                              horizontal: 6.0,
                                              vertical: 4.0,
                                            ),
                                            child: Text(
                                              'Cancel',
                                              style: TextStyle(
                                                fontFamily:
                                                    AppConstants.monoFontFamily,
                                                fontSize: 10.5,
                                                color:
                                                    studioTheme.secondaryText,
                                                fontFeatures: const <
                                                  FontFeature
                                                >[FontFeature.tabularFigures()],
                                              ),
                                            ),
                                          ),
                                        ),
                                      ] else ...<Widget>[
                                        Tooltip(
                                          message: 'Rename Project',
                                          child: TonaZeroLatencyTap(
                                            key: Key(
                                              'project_manager_rename_btn_${project.projectId}',
                                            ),
                                            semanticLabel: 'Rename Project',
                                            onTap:
                                                () => setState(() {
                                                  _renamingProjectId =
                                                      project.projectId;
                                                  _showSaveAsField = false;
                                                  _confirmDeleteProjectId =
                                                      null;
                                                  _titleFieldController.text =
                                                      project.title;
                                                }),
                                            child: Padding(
                                              padding: const EdgeInsets.all(
                                                6.0,
                                              ),
                                              child: TonaSvgIcon(
                                                TonaIcon.edit,
                                                size: 13.0,
                                                color:
                                                    studioTheme.secondaryText,
                                              ),
                                            ),
                                          ),
                                        ),
                                        Tooltip(
                                          message: 'Delete Project',
                                          child: TonaZeroLatencyTap(
                                            key: Key(
                                              'project_manager_delete_btn_${project.projectId}',
                                            ),
                                            semanticLabel: 'Delete Project',
                                            onTap:
                                                () => setState(() {
                                                  _confirmDeleteProjectId =
                                                      project.projectId;
                                                  _showSaveAsField = false;
                                                  _renamingProjectId = null;
                                                }),
                                            child: Padding(
                                              padding: const EdgeInsets.all(
                                                6.0,
                                              ),
                                              child: TonaSvgIcon(
                                                TonaIcon.trash,
                                                size: 13.0,
                                                color:
                                                    studioTheme.secondaryText,
                                              ),
                                            ),
                                          ),
                                        ),
                                      ],
                                    ],
                                  ),
                                );
                              },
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
}

class _RenameActiveProjectDialog extends StatefulWidget {
  const _RenameActiveProjectDialog({required this.controller});

  final TonaStudioController controller;

  @override
  State<_RenameActiveProjectDialog> createState() =>
      _RenameActiveProjectDialogState();
}

class _RenameActiveProjectDialogState
    extends State<_RenameActiveProjectDialog> {
  late final TextEditingController _textController;

  @override
  void initState() {
    super.initState();
    _textController = TextEditingController(
      text: widget.controller.sessionTitle,
    );
  }

  @override
  void dispose() {
    _textController.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    final trimmed = _textController.text.trim();
    if (trimmed.isNotEmpty) {
      await widget.controller.renameProject(trimmed);
    }
    if (mounted) {
      Navigator.maybeOf(context)?.maybePop();
    }
  }

  @override
  Widget build(BuildContext context) {
    final studioTheme = StudioThemeScope.resolveEffective(
      context,
      fallbackPreset: widget.controller.preferences.theme.themePreset,
      explicit: widget.controller.themeManager.theme,
    );
    return CallbackShortcuts(
      bindings: <ShortcutActivator, VoidCallback>{
        const SingleActivator(LogicalKeyboardKey.escape):
            () => Navigator.maybeOf(context)?.maybePop(),
      },
      child: FocusTraversalGroup(
        policy: WidgetOrderTraversalPolicy(),
        child: Dialog(
          key: const Key('rename_project_dialog'),
          backgroundColor: studioTheme.surface,
          surfaceTintColor: Colors.transparent,
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(10.0),
            side: BorderSide.none,
          ),
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 380.0),
            child: Padding(
              padding: const EdgeInsets.all(16.0),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  Text(
                    'Rename Project',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 13.0,
                      fontWeight: FontWeight.w700,
                      color: studioTheme.primaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                  const SizedBox(height: 10.0),
                  StudioTextInputRegion(
                    child: TextField(
                      key: const Key('rename_project_text_field'),
                      controller: _textController,
                      autofocus: true,
                      style: TextStyle(
                        fontFamily: AppConstants.monoFontFamily,
                        fontSize: 12.0,
                        color: studioTheme.primaryText,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                      decoration: InputDecoration(
                        isDense: true,
                        filled: true,
                        fillColor: studioTheme.card,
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
                          borderSide: BorderSide(
                            color: studioTheme.accentCyan,
                            width: 0.8,
                          ),
                        ),
                      ),
                      onSubmitted: (_) => unawaited(_submit()),
                    ),
                  ),
                  const SizedBox(height: 12.0),
                  Row(
                    mainAxisAlignment: MainAxisAlignment.end,
                    children: <Widget>[
                      TonaZeroLatencyTap(
                        key: const Key('rename_project_cancel_btn'),
                        onTap: () => Navigator.maybeOf(context)?.maybePop(),
                        child: Padding(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 10.0,
                            vertical: 6.0,
                          ),
                          child: Text(
                            'Cancel',
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 11.0,
                              color: studioTheme.secondaryText,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 8.0),
                      TonaZeroLatencyTap(
                        key: const Key('rename_project_save_btn'),
                        onTap: () => unawaited(_submit()),
                        child: Container(
                          padding: const EdgeInsets.symmetric(
                            horizontal: 12.0,
                            vertical: 6.0,
                          ),
                          decoration: BoxDecoration(
                            color: studioTheme.card,
                            borderRadius: BorderRadius.circular(5.0),
                          ),
                          child: Text(
                            'Save',
                            style: TextStyle(
                              fontFamily: AppConstants.monoFontFamily,
                              fontSize: 11.0,
                              fontWeight: FontWeight.w700,
                              color: studioTheme.accentCyan,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
