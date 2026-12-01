part of 'preset_browser_dialog.dart';

Widget _buildPresetBrowserScaffold({
  required bool isFactory,
  required StudioThemeData theme,
  required StudioThemeManager? themeManager,
  required bool isCompact,
  required String title,
  Widget? headerExtra,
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
                  maxWidth: isFactory ? 640.0 : 620.0,
                  maxHeight: isFactory ? 468.0 : 480.0,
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
                    StudioTextInputRegion(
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

class _PresetBrowserDialogState extends State<PresetBrowserDialog> {
  final TextEditingController _searchController = TextEditingController();
  String _searchQuery = '';

  @override
  void initState() {
    super.initState();
    _searchController.addListener(_onSearchChanged);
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

  List<TonaPresetEntry> get _filteredPresets =>
      _searchQuery.isEmpty
          ? widget.controller.presets
          : widget.controller.presets
              .where(
                (TonaPresetEntry p) =>
                    p.name.toLowerCase().contains(_searchQuery) ||
                    p.genre.toLowerCase().contains(_searchQuery) ||
                    p.description.toLowerCase().contains(_searchQuery) ||
                    p.bpm.toStringAsFixed(0).contains(_searchQuery),
              )
              .toList(growable: false);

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
      return _buildPresetBrowserScaffold(
        isFactory: true,
        theme: theme,
        themeManager:
            StudioThemeScope.maybeOf(context)?.themeManager ??
            widget.controller.themeManager,
        isCompact: isCompact,
        title: 'Presets & Templates (${presets.length})',
        onClose: () => Navigator.maybeOf(context)?.maybePop(),
        searchController: _searchController,
        searchHint:
            isCompact
                ? 'Search presets by name, genre, or BPM...'
                : 'Search presets by name, genre, description, or BPM...',
        onSearchChanged:
            (String v) => setState(() => _searchQuery = v.trim().toLowerCase()),
        emptyText:
            _searchQuery.isEmpty
                ? 'No factory presets loaded.'
                : 'No presets match "$_searchQuery".',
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
                accent: lavender,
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
            trailing: _buildPresetLoadButton(
              theme: theme,
              key: Key('load_preset_btn_${p.id}'),
              isActive: p.name == widget.controller.activePresetName,
              onPressed: loadAndClose,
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
class StudioStatusBannerStrip extends StatelessWidget {
  const StudioStatusBannerStrip({required this.controller, super.key});

  final TonaStudioController controller;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge(<Listenable?>[
      controller,
      controller.themeManager,
      StudioThemeScope.maybeOf(context)?.themeManager,
    ]),
    builder: (BuildContext context, _) {
      final msg = controller.lastStatusBanner ?? '';
      final theme = _resolvePresetDialogTheme(context, controller);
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
                  onDoubleTap: controller.dismissStatusBanner,
                ),
              ),
            ),
            const SizedBox(width: 6.0),
            InkWell(
              key: const Key('dismiss_status_banner_btn'),
              borderRadius: BorderRadius.circular(5.0),
              onTap: controller.dismissStatusBanner,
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
