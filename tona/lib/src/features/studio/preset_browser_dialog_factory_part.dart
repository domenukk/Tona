part of 'preset_browser_dialog.dart';

Widget _buildPresetBrowserScaffold({
  required bool isFactory,
  required StudioThemeData theme,
  required StudioThemeManager? themeManager,
  required bool isCompact,
  required String title,
  Widget? headerExtra,
  Widget? filterStrip,
  required VoidCallback onClose,
  required TextEditingController searchController,
  required String searchHint,
  required ValueChanged<String> onSearchChanged,
  required String emptyText,
  required int itemCount,
  required IndexedWidgetBuilder itemBuilder,
}) {
  final spacing = isFactory ? 10.0 : 12.0;
  final itemGap = isFactory ? (isCompact ? 3.0 : 6.0) : 6.0;
  return StudioThemeScope(
    theme: theme,
    themeManager: themeManager,
    child: CallbackShortcuts(
      bindings: <ShortcutActivator, VoidCallback>{
        const SingleActivator(LogicalKeyboardKey.escape): onClose,
      },
      child: Actions(
        actions: <Type, Action<Intent>>{
          DismissIntent: CallbackAction<DismissIntent>(
            onInvoke: (_) {
              onClose();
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
              key: Key(
                isFactory
                    ? 'preset_browser_dialog'
                    : 'device_preset_browser_dialog',
              ),
              backgroundColor: theme.surface,
              surfaceTintColor: Colors.transparent,
              insetPadding: const EdgeInsets.symmetric(
                horizontal: 14.0,
                vertical: 20.0,
              ),
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(10.0),
                side: const BorderSide(width: 0.0, style: BorderStyle.none),
              ),
              child: Container(
                constraints: BoxConstraints(
                  maxWidth: isFactory ? 680.0 : 620.0,
                  maxHeight: isFactory ? 540.0 : 480.0,
                ),
                padding: EdgeInsets.all(isCompact ? 12.0 : 18.0),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    Row(
                      children: <Widget>[
                        Expanded(
                          child: Align(
                            alignment: Alignment.centerLeft,
                            child: _buildPresetTextBadge(
                              key: Key(
                                isFactory
                                    ? 'preset_browser_title_badge'
                                    : 'device_preset_dialog_title_badge',
                              ),
                              text: title,
                              color: theme.primaryText,
                              fontSize: 12.0,
                              fontWeight: FontWeight.w600,
                              height: 28.0,
                              padH: 10.0,
                              icon: TonaIcon.musicLibrary,
                              iconSize: 14.0,
                              iconColor: theme.secondaryText,
                              onDoubleTap: searchController.clear,
                            ),
                          ),
                        ),
                        if (headerExtra != null) ...<Widget>[
                          const SizedBox(width: 8.0),
                          headerExtra,
                        ],
                        const SizedBox(width: 8.0),
                        InkWell(
                          key: Key(
                            isFactory
                                ? 'preset_browser_close_button'
                                : 'device_preset_dialog_close_button',
                          ),
                          borderRadius: BorderRadius.circular(5.0),
                          onTap: onClose,
                          child: Container(
                            width: 28.0,
                            height: 28.0,
                            alignment: Alignment.center,
                            decoration: BoxDecoration(
                              color: theme.card,
                              borderRadius: BorderRadius.circular(5.0),
                            ),
                            child: TonaSvgIcon(
                              TonaIcon.close,
                              size: 14.0,
                              color: theme.secondaryText,
                            ),
                          ),
                        ),
                      ],
                    ),
                    SizedBox(height: spacing),
                    Semantics(
                      textField: true,
                      container: true,
                      label: searchHint,
                      child: StudioTextInputRegion(
                        child: TextField(
                          key: Key(
                            isFactory
                                ? 'input_factory_preset_search'
                                : 'input_preset_search',
                          ),
                          controller: searchController,
                          onChanged: onSearchChanged,
                          selectionControls: EmptyTextSelectionControls(),
                          style: TextStyle(
                            fontSize: 12.5,
                            color: theme.primaryText,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                          decoration: _presetInputDecoration(
                            theme: theme,
                            hintText: searchHint,
                            prefixIcon: Padding(
                              padding: const EdgeInsets.all(10.0),
                              child: TonaSvgIcon(
                                TonaIcon.search,
                                size: 14.0,
                                color: theme.secondaryText,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                    if (filterStrip != null) ...<Widget>[
                      const SizedBox(height: 8.0),
                      filterStrip,
                    ],
                    SizedBox(height: isCompact ? 6.0 : spacing),
                    Expanded(
                      child:
                          itemCount == 0
                              ? Center(
                                child: _buildPresetTextBadge(
                                  key: Key(
                                    isFactory
                                        ? 'factory_preset_empty_badge'
                                        : 'device_preset_empty_badge',
                                  ),
                                  text: emptyText,
                                  color: theme.secondaryText,
                                  fontWeight: null,
                                  height: 24.0,
                                  padH: 10.0,
                                  onDoubleTap: searchController.clear,
                                ),
                              )
                              : ListView.separated(
                                itemCount: itemCount,
                                separatorBuilder:
                                    (_, _) => SizedBox(height: itemGap),
                                itemBuilder: itemBuilder,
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
}

/// Modal Dialog browsing all built-in factory compositions (`controller.presets`) from Rust (`Track AR.3`).
class PresetBrowserDialog extends StatefulWidget {
  const PresetBrowserDialog({required this.controller, super.key});

  final TonaStudioController controller;

  static String cleanPresetDescription(
    String rawDesc, {
    String genre = '',
    String bpmStr = '',
  }) {
    var text = rawDesc.trim();
    final gLow = _PresetBrowserDialogState._cleanGenre(genre).toLowerCase();
    for (int pass = 0; pass < 3; pass++) {
      int sepIdx = -1, sepLen = 0;
      for (final String sep in const <String>[' — ', ' – ', ' - ', ' · ']) {
        final idx = text.indexOf(sep);
        if (idx > 0 && idx <= 56 && (sepIdx < 0 || idx < sepIdx)) {
          sepIdx = idx;
          sepLen = sep.length;
        }
      }
      if (sepIdx < 0) break;
      final head = text.substring(0, sepIdx).trim(), hLow = head.toLowerCase();
      final pIdx = hLow.indexOf('(');
      final cleanHead =
          (hLow.endsWith(')') && pIdx > 0)
              ? hLow.substring(0, pIdx).trim()
              : hLow;
      final isBpm =
          (hLow.endsWith('bpm') || hLow.endsWith('bpm)')) &&
          hLow.codeUnits.any((int c) => c >= 0x30 && c <= 0x39);
      final isGenre =
          gLow.isNotEmpty &&
          (cleanHead == gLow ||
              gLow.contains(cleanHead) ||
              cleanHead.contains(gLow) ||
              hLow == '$gLow · ${bpmStr.toLowerCase()} bpm');
      if (isBpm || isGenre) {
        text = text.substring(sepIdx + sepLen).trim();
      } else {
        break;
      }
    }
    return text.isEmpty ? rawDesc.trim() : text;
  }

  @override
  State<PresetBrowserDialog> createState() => _PresetBrowserDialogState();
}

enum _SongPresetFilter {
  all('All', null),
  saved('Saved', TonaPresetSourceKind.userSaved),
  templates('Templates', TonaPresetSourceKind.starter),
  examples('Examples', TonaPresetSourceKind.example),
  visuals('Visuals', TonaPresetSourceKind.visual),
  suite('Suite', TonaPresetSourceKind.suite);

  const _SongPresetFilter(this.label, this.kind);
  final String label;
  final TonaPresetSourceKind? kind;
}

class _PresetBrowserDialogState extends State<PresetBrowserDialog> {
  final TextEditingController _searchController = TextEditingController();
  String _searchQuery = '';
  _SongPresetFilter _activeFilter = _SongPresetFilter.all;

  @override
  void initState() {
    super.initState();
    _searchController.addListener(_onSearchChanged);
    unawaited(widget.controller.loadBundledExamplesCatalog());
  }

  void _onSearchChanged() => setState(
    () => _searchQuery = _searchController.text.trim().toLowerCase(),
  );

  @override
  void dispose() {
    _searchController.removeListener(_onSearchChanged);
    _searchController.dispose();
    super.dispose();
  }

  static String _cleanGenre(String rawGenre) {
    final trimmed = rawGenre.trim();
    const prefix = 'full composition /';
    return trimmed.toLowerCase().startsWith(prefix)
        ? trimmed.substring(prefix.length).trim()
        : trimmed;
  }

  List<TonaPresetEntry> get _filteredPresets {
    final all = widget.controller.allSongsAndPresets;
    final kind = _activeFilter.kind;
    return all
        .where((TonaPresetEntry p) {
          if (kind != null && p.sourceKind != kind) return false;
          if (_searchQuery.isEmpty) return true;
          return p.name.toLowerCase().contains(_searchQuery) ||
              p.genre.toLowerCase().contains(_searchQuery) ||
              p.description.toLowerCase().contains(_searchQuery) ||
              p.relPath.toLowerCase().contains(_searchQuery) ||
              p.bpm.toStringAsFixed(0).contains(_searchQuery);
        })
        .toList(growable: false);
  }

  Future<void> _downloadSongPreset(TonaPresetEntry preset) async {
    try {
      final stem = StudioExportFileSaver.sanitizeExportFileStem(
        preset.name,
        fallback: 'song_preset',
      );
      final filename = '$stem.tona';
      await StudioExportFileSaver.saveOrDownload(
        filename: filename,
        bytes: Uint8List.fromList(utf8.encode(preset.code)),
        mimeType: 'text/plain;charset=utf-8',
        desktopStorageDir: widget.controller.bridge.storageDirPath,
      );
      if (mounted) {
        ScaffoldMessenger.maybeOf(
          context,
        )?.showSnackBar(SnackBar(content: Text('Exported $filename')));
      }
    } on Object catch (err) {
      if (mounted) {
        ScaffoldMessenger.maybeOf(
          context,
        )?.showSnackBar(SnackBar(content: Text('Export failed: $err')));
      }
    }
  }

  void _showSaveSongPresetPrompt(StudioThemeData theme) {
    final initialTitle =
        widget.controller.activePresetName.trim().isNotEmpty
            ? widget.controller.activePresetName.trim()
            : 'My Song Preset';
    final nameController = TextEditingController(text: initialTitle);
    final tm =
        StudioThemeScope.maybeOf(context)?.themeManager ??
        widget.controller.themeManager;

    void commitSave(BuildContext dialogCtx) {
      final trimmed = nameController.text.trim();
      if (trimmed.isNotEmpty) {
        widget.controller.saveUserSongPreset(name: trimmed);
        if (mounted) {
          setState(() => _activeFilter = _SongPresetFilter.saved);
        }
      }
      Navigator.of(dialogCtx).pop();
    }

    Future<void>? routeCompleted;
    showDialog<void>(
      context: context,
      builder: (BuildContext ctx) {
        routeCompleted ??= ModalRoute.of(ctx)?.completed;
        return StudioThemeScope(
          theme: theme,
          themeManager: tm,
          child: CallbackShortcuts(
            bindings: <ShortcutActivator, VoidCallback>{
              const SingleActivator(LogicalKeyboardKey.escape):
                  () => Navigator.maybeOf(ctx)?.maybePop(),
            },
            child: AlertDialog(
              backgroundColor: theme.surface,
              surfaceTintColor: Colors.transparent,
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(10.0),
                side: const BorderSide(width: 0.0, style: BorderStyle.none),
              ),
              title: Align(
                alignment: Alignment.centerLeft,
                child: _buildPresetTextBadge(
                  key: const Key('save_song_preset_prompt_title'),
                  text: 'Save Song as Preset',
                  color: theme.primaryText,
                  fontSize: 12.0,
                  lineHeight: 1.0,
                ),
              ),
              content: StudioTextInputRegion(
                child: TextField(
                  key: const Key('input_song_preset_name'),
                  controller: nameController,
                  autofocus: true,
                  selectionControls: EmptyTextSelectionControls(),
                  onSubmitted: (_) => commitSave(ctx),
                  style: TextStyle(
                    fontSize: 13.0,
                    color: theme.primaryText,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                  decoration: _presetInputDecoration(
                    theme: theme,
                    labelText: 'Song Preset Name',
                    hintText: 'e.g. Late Night House Sketch',
                    contentPadding: const EdgeInsets.symmetric(
                      horizontal: 10.0,
                      vertical: 9.0,
                    ),
                  ),
                ),
              ),
              actions: <Widget>[
                TextButton(
                  key: const Key('btn_cancel_save_song_preset'),
                  onPressed: () => Navigator.of(ctx).pop(),
                  style: TextButton.styleFrom(
                    foregroundColor: theme.secondaryText,
                    backgroundColor: theme.card,
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    visualDensity: VisualDensity.compact,
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(5.0),
                      side: BorderSide.none,
                    ),
                  ),
                  child: Text(
                    'Cancel',
                    style: TextStyle(
                      color: theme.secondaryText,
                      height: 1.0,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ),
                _buildPresetLoadButton(
                  theme: theme,
                  key: const Key('btn_confirm_save_song_preset'),
                  label: 'Save',
                  onPressed: () => commitSave(ctx),
                ),
              ],
            ),
          ),
        );
      },
    ).whenComplete(() {
      (routeCompleted ?? Future<void>.value()).whenComplete(
        () => WidgetsBinding.instance.addPostFrameCallback(
          (_) => nameController.dispose(),
        ),
      );
    });
  }

  Widget _buildSaveSongButton(StudioThemeData theme) => ElevatedButton.icon(
    key: const Key('btn_save_song_preset'),
    style: ElevatedButton.styleFrom(
      backgroundColor: theme.card,
      foregroundColor: theme.primaryText,
      elevation: 0.0,
      shadowColor: Colors.transparent,
      surfaceTintColor: Colors.transparent,
      minimumSize: const Size(0, 28.0),
      fixedSize: const Size.fromHeight(28.0),
      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
      visualDensity: VisualDensity.compact,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(5.0),
        side: BorderSide.none,
      ),
      padding: const EdgeInsets.symmetric(horizontal: 10.0),
    ),
    onPressed: () => _showSaveSongPresetPrompt(theme),
    icon: TonaSvgIcon(TonaIcon.add, size: 13.0, color: theme.secondaryText),
    label: Text(
      'Save Current',
      style: TextStyle(
        fontSize: 11.5,
        height: 1.0,
        fontWeight: FontWeight.w600,
        fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
        color: theme.primaryText,
      ),
    ),
  );

  Widget _buildFilterStrip(StudioThemeData theme, bool isLight) {
    final all = widget.controller.allSongsAndPresets;
    final activeCyan = _presetContrastAccent(theme.accentCyan, isLight);
    return SingleChildScrollView(
      scrollDirection: Axis.horizontal,
      child: Row(
        children: <Widget>[
          for (final _SongPresetFilter f
              in _SongPresetFilter.values) ...<Widget>[
            () {
              final count =
                  f.kind == null
                      ? all.length
                      : all.where((p) => p.sourceKind == f.kind).length;
              final selected = _activeFilter == f;
              final chipLabel = count > 0 ? '${f.label} ($count)' : f.label;
              return Padding(
                padding: const EdgeInsets.only(right: 4.0),
                child: Semantics(
                  button: true,
                  selected: selected,
                  container: true,
                  excludeSemantics: true,
                  label: chipLabel,
                  child: InkWell(
                    key: Key('preset_filter_chip_${f.name}'),
                    borderRadius: BorderRadius.circular(5.0),
                    onTap: () => setState(() => _activeFilter = f),
                    child: Container(
                      height: 24.0,
                      padding: const EdgeInsets.symmetric(horizontal: 8.0),
                      alignment: Alignment.center,
                      decoration: BoxDecoration(
                        color:
                            selected
                                ? activeCyan.withValues(
                                  alpha: isLight ? 0.16 : 0.20,
                                )
                                : Colors.transparent,
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      child: Text(
                        chipLabel,
                        style: TextStyle(
                          fontSize: 11.0,
                          height: 1.0,
                          fontWeight:
                              selected ? FontWeight.w700 : FontWeight.w500,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                          color: selected ? activeCyan : theme.secondaryText,
                        ),
                      ),
                    ),
                  ),
                ),
              );
            }(),
          ],
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      widget.controller,
      widget.controller.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) {
      final presets = _filteredPresets;
      final isCompact = MediaQuery.sizeOf(context).width < 600.0;
      final theme = _resolvePresetDialogTheme(context, widget.controller);
      final isLight = _isLightPresetTheme(theme);
      final lavender = _presetContrastAccent(theme.accentLavender, isLight);
      final cyan = _presetContrastAccent(theme.accentCyan, isLight);
      final emptyMsg =
          _searchQuery.isNotEmpty
              ? 'No songs or presets match "$_searchQuery".'
              : (_activeFilter == _SongPresetFilter.saved
                  ? 'No saved song presets yet — click Save Current to store this song.'
                  : 'No presets loaded.');
      return _buildPresetBrowserScaffold(
        isFactory: true,
        theme: theme,
        themeManager:
            StudioThemeScope.maybeOf(context)?.themeManager ??
            widget.controller.themeManager,
        isCompact: isCompact,
        title: 'Presets & Templates (${presets.length})',
        headerExtra: _buildSaveSongButton(theme),
        filterStrip: _buildFilterStrip(theme, isLight),
        onClose: () => Navigator.maybeOf(context)?.maybePop(),
        searchController: _searchController,
        searchHint:
            isCompact
                ? 'Search songs, examples, genre, or BPM...'
                : 'Search songs, examples, visuals, genre, description, or BPM...',
        onSearchChanged:
            (String v) => setState(() => _searchQuery = v.trim().toLowerCase()),
        emptyText: emptyMsg,
        itemCount: presets.length,
        itemBuilder: (BuildContext ctx, int index) {
          final p = presets[index];
          final cleanGenre = _cleanGenre(p.genre);
          final bpmStr = p.bpm.toStringAsFixed(0);
          void loadAndClose() {
            widget.controller.loadPreset(p);
            Navigator.maybeOf(ctx)?.maybePop();
          }

          return _buildPresetItemCard(
            cardKey: Key('factory_preset_card_${p.id}'),
            tileKey: Key('preset_item_${p.id}'),
            onTap: loadAndClose,
            titleChildren: <Widget>[
              _buildPresetTextBadge(
                key: Key('factory_preset_title_badge_${p.id}'),
                text: p.name,
                color: theme.primaryText,
              ),
              _buildPresetAccentPill(
                key: Key('factory_preset_genre_badge_${p.id}'),
                text: cleanGenre,
                accent: p.isUserSaved ? cyan : lavender,
                onDoubleTap: () {
                  _searchController.text =
                      _searchQuery == cleanGenre.toLowerCase()
                          ? ''
                          : cleanGenre;
                },
              ),
              _buildPresetAccentPill(
                key: Key('factory_preset_bpm_badge_${p.id}'),
                text: '$bpmStr BPM',
                accent: cyan,
                mono: true,
                onDoubleTap: () {
                  _searchController.text = _searchQuery == bpmStr ? '' : bpmStr;
                },
              ),
            ],
            descBadge: _buildPresetTextBadge(
              key: Key('factory_preset_desc_badge_${p.id}'),
              text: PresetBrowserDialog.cleanPresetDescription(
                p.description,
                genre: cleanGenre,
                bpmStr: bpmStr,
              ),
              color: theme.secondaryText,
              fontSize: 10.5,
              fontWeight: null,
              lineHeight: 1.0,
            ),
            trailing: Row(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                if (p.isUserSaved) ...<Widget>[
                  IconButton(
                    key: Key('delete_song_preset_btn_${p.id}'),
                    tooltip: 'Delete saved song preset',
                    onPressed:
                        () => widget.controller.deleteUserSongPreset(
                          id: p.id,
                          name: p.name,
                        ),
                    constraints: const BoxConstraints.tightFor(
                      width: 28.0,
                      height: 28.0,
                    ),
                    padding: EdgeInsets.zero,
                    visualDensity: VisualDensity.compact,
                    splashRadius: 14.0,
                    icon: TonaSvgIcon(
                      TonaIcon.trash,
                      size: 13.0,
                      color: theme.secondaryText,
                    ),
                  ),
                  IconButton(
                    key: Key('export_song_preset_btn_${p.id}'),
                    tooltip: 'Download .tona',
                    onPressed: () => unawaited(_downloadSongPreset(p)),
                    constraints: const BoxConstraints.tightFor(
                      width: 28.0,
                      height: 28.0,
                    ),
                    padding: EdgeInsets.zero,
                    visualDensity: VisualDensity.compact,
                    splashRadius: 14.0,
                    icon: TonaSvgIcon(
                      TonaIcon.download,
                      size: 13.0,
                      color: theme.secondaryText,
                    ),
                  ),
                  const SizedBox(width: 2.0),
                ],
                _buildPresetLoadButton(
                  theme: theme,
                  key: Key('load_preset_btn_${p.id}'),
                  isActive: p.name == widget.controller.activePresetName,
                  onPressed: loadAndClose,
                ),
              ],
            ),
          );
        },
      );
    },
  );
}

/// Consolidated preset quick-loader modal delegating to [PresetBrowserDialog] as the single source of truth.
class PresetQuickLoaderModal extends StatelessWidget {
  const PresetQuickLoaderModal({required this.controller, super.key});

  final TonaStudioController controller;

  @override
  Widget build(BuildContext context) =>
      PresetBrowserDialog(controller: controller);
}

/// Dismissible status banner strip rendered below the top transport header when
/// `controller.lastStatusBanner != null` (`Track AR.3`).
class StudioStatusBannerStrip extends StatefulWidget {
  const StudioStatusBannerStrip({required this.controller, super.key});

  final TonaStudioController controller;

  @override
  State<StudioStatusBannerStrip> createState() =>
      _StudioStatusBannerStripState();
}

class _StudioStatusBannerStripState extends State<StudioStatusBannerStrip> {
  static const Duration _kTransientBannerLifetime = Duration(
    milliseconds: 4500,
  );
  Timer? _autoDismissTimer;
  String? _scheduledMessage;

  static bool _isStickyErrorBanner(String msg) {
    final lower = msg.toLowerCase();
    return lower.contains('fail') ||
        lower.contains('error') ||
        lower.contains('cannot') ||
        lower.contains('invalid');
  }

  void _scheduleAutoDismissIfTransient(String msg) {
    if (msg.isEmpty || _isStickyErrorBanner(msg)) {
      _autoDismissTimer?.cancel();
      _autoDismissTimer = null;
      _scheduledMessage = null;
      return;
    }
    if (_scheduledMessage == msg && (_autoDismissTimer?.isActive ?? false)) {
      return;
    }
    _autoDismissTimer?.cancel();
    _scheduledMessage = msg;
    _autoDismissTimer = Timer(_kTransientBannerLifetime, () {
      if (!mounted) return;
      if (widget.controller.lastStatusBanner == msg) {
        widget.controller.dismissStatusBanner();
      }
    });
  }

  @override
  void dispose() {
    _autoDismissTimer?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      widget.controller,
      widget.controller.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) {
      final msg = widget.controller.lastStatusBanner ?? '';
      _scheduleAutoDismissIfTransient(msg);
      if (msg.isEmpty ||
          (widget.controller.hasActiveCompileErrors &&
              _isStickyErrorBanner(msg))) {
        return const SizedBox.shrink();
      }
      final theme = _resolvePresetDialogTheme(context, widget.controller);
      return Container(
        key: AppConstants.statusBannerStripKey,
        height: 26.0,
        color: theme.card,
        padding: const EdgeInsets.symmetric(
          horizontal: AppConstants.horizontalPadding,
        ),
        child: Row(
          children: <Widget>[
            Expanded(
              child: Align(
                alignment: Alignment.centerLeft,
                child: _buildPresetTextBadge(
                  key: const Key('status_banner_message_badge'),
                  text: msg,
                  color: theme.primaryText,
                  fontSize: 10.0,
                  fontWeight: null,
                  lineHeight: 1.0,
                  padH: 7.0,
                  mono: true,
                  icon: TonaIcon.info,
                  iconSize: 12.0,
                  iconColor: theme.secondaryText,
                  onDoubleTap: widget.controller.dismissStatusBanner,
                ),
              ),
            ),
            const SizedBox(width: 6.0),
            InkWell(
              key: const Key('dismiss_status_banner_btn'),
              borderRadius: BorderRadius.circular(5.0),
              onTap: widget.controller.dismissStatusBanner,
              child: Container(
                width: 20.0,
                height: 20.0,
                alignment: Alignment.center,
                decoration: BoxDecoration(
                  color: theme.surface,
                  borderRadius: BorderRadius.circular(5.0),
                ),
                child: TonaSvgIcon(
                  TonaIcon.close,
                  size: 12.0,
                  color: theme.secondaryText,
                ),
              ),
            ),
          ],
        ),
      );
    },
  );
}
