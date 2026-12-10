part of 'project_manager_dialog.dart';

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
    final preset = widget.controller.activePresetName.trim();
    final raw = widget.controller.sessionTitle;
    _textController = TextEditingController(
      text:
          (raw.trim().toLowerCase() == 'live studio session' &&
                  preset.isNotEmpty)
              ? preset
              : raw,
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

extension _ProjectManagerLibrarySongsExt on _ProjectManagerDialogState {
  Widget _buildSongsSourceTabs({
    required StudioThemeData studioTheme,
    required Color accent,
    required int mySongsCount,
    required int librarySongsCount,
  }) {
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    Widget tabPill({
      required Key key,
      required String label,
      required bool selected,
      required VoidCallback onTap,
    }) {
      return TonaZeroLatencyTap.ink(
        gestureKey: key,
        onTap: onTap,
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          constraints: const BoxConstraints(minHeight: 30.0),
          padding: const EdgeInsets.symmetric(horizontal: 10.0, vertical: 5.0),
          decoration: BoxDecoration(
            color:
                selected
                    ? accent.withValues(alpha: isLight ? 0.16 : 0.22)
                    : Colors.transparent,
            borderRadius: BorderRadius.circular(5.0),
          ),
          alignment: Alignment.center,
          child: Text(
            label,
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 10.5,
              fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
              color: selected ? accent : studioTheme.secondaryText,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
        ),
      );
    }

    return Row(
      children: <Widget>[
        tabPill(
          key: const Key('songs_tab_my_songs'),
          label: 'My Songs ($mySongsCount)',
          selected: !_showLibrarySongs,
          onTap: () {
            if (_showLibrarySongs) {
              _refreshDialogState(() => _showLibrarySongs = false);
            }
          },
        ),
        const SizedBox(width: 4.0),
        tabPill(
          key: const Key('songs_tab_library_songs'),
          label: 'Built-in Songs ($librarySongsCount)',
          selected: _showLibrarySongs,
          onTap: () {
            if (!_showLibrarySongs) {
              _refreshDialogState(() => _showLibrarySongs = true);
            }
          },
        ),
      ],
    );
  }

  Widget _buildLibrarySongsList({
    required BuildContext context,
    required StudioThemeData studioTheme,
    required Color accent,
  }) {
    final q = _songSearchQuery.trim().toLowerCase();
    final songs = widget.controller.allSongsAndPresets
        .where((TonaPresetEntry s) {
          if (q.isEmpty) return true;
          return s.name.toLowerCase().contains(q) ||
              s.genre.toLowerCase().contains(q) ||
              s.description.toLowerCase().contains(q);
        })
        .toList(growable: false);
    final activeName = widget.controller.activePresetName.trim().toLowerCase();

    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        StudioTextInputRegion(
          child: TextField(
            key: const Key('songs_library_search_input'),
            controller: _songSearchController,
            onChanged:
                (String v) => _refreshDialogState(() => _songSearchQuery = v),
            style: TextStyle(
              fontFamily: AppConstants.monoFontFamily,
              fontSize: 11.5,
              color: studioTheme.primaryText,
              fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
            ),
            decoration: InputDecoration(
              isDense: true,
              hintText: 'Filter songs by title or genre...',
              hintStyle: TextStyle(
                fontFamily: AppConstants.monoFontFamily,
                fontSize: 11.0,
                color: studioTheme.secondaryText,
                fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
              ),
              filled: true,
              fillColor: studioTheme.card,
              contentPadding: const EdgeInsets.symmetric(
                horizontal: 10.0,
                vertical: 8.0,
              ),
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
                borderSide: BorderSide(color: accent, width: 0.8),
              ),
            ),
          ),
        ),
        const SizedBox(height: 6.0),
        Flexible(
          child: ListView.separated(
            shrinkWrap: true,
            itemCount: songs.length,
            separatorBuilder: (_, _) => const SizedBox(height: 3.0),
            itemBuilder: (BuildContext _, int idx) {
              final song = songs[idx];
              final isActive = song.name.trim().toLowerCase() == activeName;
              final meta = <String>[
                if (song.genre.isNotEmpty) song.genre,
                if (song.bpm > 0) '${song.bpm.round()} BPM',
              ].join(' · ');
              return TonaZeroLatencyTap.ink(
                gestureKey: Key('songs_library_row_${song.id}'),
                onTap: () {
                  widget.controller.loadPreset(song);
                  if (context.mounted && Navigator.canPop(context)) {
                    Navigator.of(context).pop();
                  }
                },
                borderRadius: BorderRadius.circular(5.0),
                child: Container(
                  constraints: const BoxConstraints(minHeight: 42.0),
                  padding: const EdgeInsets.symmetric(
                    horizontal: 10.0,
                    vertical: 7.0,
                  ),
                  decoration: BoxDecoration(
                    color:
                        isActive
                            ? studioTheme.interactiveSurface
                            : Colors.transparent,
                    borderRadius: BorderRadius.circular(5.0),
                  ),
                  child: Row(
                    children: <Widget>[
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            Text(
                              song.name,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                fontFamily: AppConstants.uiFontFamily,
                                fontSize: 12.0,
                                fontWeight:
                                    isActive
                                        ? FontWeight.w700
                                        : FontWeight.w500,
                                color:
                                    isActive ? accent : studioTheme.primaryText,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                              ),
                            ),
                            if (meta.isNotEmpty)
                              Text(
                                meta,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontFamily: AppConstants.monoFontFamily,
                                  fontSize: 10.0,
                                  color: studioTheme.secondaryText,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                              ),
                          ],
                        ),
                      ),
                      if (isActive)
                        Text(
                          'Open',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.0,
                            fontWeight: FontWeight.w700,
                            color: accent,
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
          ),
        ),
      ],
    );
  }
}
