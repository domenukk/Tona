import 'dart:async' show unawaited;
import 'dart:math' as math;

import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../core/bridge/tona_rust_bridge.dart';
import '../../core/constants/app_constants.dart';
import '../../core/models/studio_models.dart';
import '../../core/models/studio_preferences_models.dart';
import '../../core/protocol/studio_protocol.g.dart';
import '../browser/left_collapsible_browser.dart';
import '../export/export_studio_modal.dart';
import '../midi/midi.dart';
import '../preferences/preferences_modal.dart';
import '../preferences/theme_manager.dart';
import '../studio/docking_layout_engine.dart';
import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

part 'command_palette_modal_export_items_part.dart';
part 'command_palette_modal_items_part.dart';

/// Categories grouping command palette entries (M6.5).
enum CommandPaletteCategory {
  action('Action', TonaIcon.bolt, Color(0xFF38BDF8)),
  dsp('DSP', TonaIcon.sliders, Color(0xFFA855F7)),
  marker('Marker', TonaIcon.flag, Color(0xFFF59E0B));

  const CommandPaletteCategory(this.displayName, this.icon, this.color);
  final String displayName;
  final TonaIcon icon;
  final Color color;
}

/// An executable command, device insert action, or arrangement marker navigation target (M6.5).
@immutable
class CommandPaletteItem {
  const CommandPaletteItem({
    required this.id,
    required this.title,
    required this.category,
    required this.onExecute,
    this.subtitle,
    this.shortcutBadge,
    this.icon,
    this.keywords = const <String>[],
    this.shortcutAction,
    this.beat,
  });

  final String id;
  final String title;
  final CommandPaletteCategory category;
  final VoidCallback onExecute;
  final String? subtitle;
  final String? shortcutBadge;
  final TonaIcon? icon;
  final List<String> keywords;
  final StudioShortcutAction? shortcutAction;
  final double? beat;

  @override
  String toString() => 'CommandPaletteItem($id, $title, $category)';
}

/// Formats a shortcut chord (e.g. `'Meta+KeyE'` -> `'Cmd+E'`) into a font-safe compact badge.
String formatShortcutBadge(String chord) {
  if (chord.isEmpty) return '';
  return chord
      .replaceAll('Meta+', 'Cmd+')
      .replaceAll('Control+', 'Ctrl+')
      .replaceAll('Alt+', 'Alt+')
      .replaceAll('Shift+', 'Shift+')
      .replaceAll('Key', '')
      .replaceAll('Digit', '')
      .replaceAll('Equals', '=')
      .replaceAll('Equal', '=')
      .replaceAll('Comma', ',')
      .replaceAll('Period', '.')
      .replaceAll('Slash', '/')
      .replaceAll('Minus', '-')
      .replaceAll('BracketLeft', '[')
      .replaceAll('BracketRight', ']');
}

/// High-density modal command palette inspired by Bitwig Commander and Ableton Live (M6.5).
class CommandPaletteModal extends StatefulWidget {
  const CommandPaletteModal({
    required this.controller,
    this.onActionExecuted,
    this.additionalItems,
    this.initialQuery = '',
    super.key,
  });

  final TonaStudioController controller;
  final ValueChanged<CommandPaletteItem>? onActionExecuted;
  final List<CommandPaletteItem>? additionalItems;
  final String initialQuery;

  /// Displays the modal dialog over the active navigator.
  static Future<T?> show<T>(
    BuildContext context, {
    required TonaStudioController controller,
    ValueChanged<CommandPaletteItem>? onActionExecuted,
    List<CommandPaletteItem>? additionalItems,
    String initialQuery = '',
  }) {
    if (Navigator.maybeOf(context) == null) return Future<T?>.value();
    final scoped = StudioThemeScope.maybeOf(context);
    return showDialog<T>(
      context: context,
      barrierDismissible: true,
      barrierColor: Colors.black.withValues(alpha: 0.65),
      builder: (BuildContext ctx) {
        final modal = CommandPaletteModal(
          controller: controller,
          onActionExecuted: onActionExecuted,
          additionalItems: additionalItems,
          initialQuery: initialQuery,
        );
        return scoped == null
            ? modal
            : StudioThemeScope(
              theme: scoped.theme,
              themeManager: scoped.themeManager,
              child: modal,
            );
      },
    );
  }

  @override
  State<CommandPaletteModal> createState() => CommandPaletteModalState();
}

class CommandPaletteModalState extends State<CommandPaletteModal> {
  late final TextEditingController _searchController;
  late final FocusNode _searchFocusNode;
  final ScrollController _scrollController = ScrollController();

  List<CommandPaletteItem> _allItems = const <CommandPaletteItem>[];
  List<CommandPaletteItem> _filteredItems = const <CommandPaletteItem>[];
  int _selectedIndex = 0;

  List<CommandPaletteItem> get filteredItems => _filteredItems;
  int get selectedIndex => _selectedIndex;

  @override
  void initState() {
    super.initState();
    _searchController = TextEditingController(text: widget.initialQuery);
    _searchFocusNode = FocusNode(
      debugLabel: 'command_palette_search_focus',
      onKeyEvent: _handleSearchKeyEvent,
    );
    _buildItems();
    _filterItems(_searchController.text);
    _searchController.addListener(_onSearchChanged);
    widget.controller.addListener(_onControllerChanged);
    widget.controller.themeManager.addListener(_onControllerChanged);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) {
        _searchFocusNode.requestFocus();
      }
    });
  }

  @override
  void didUpdateWidget(covariant CommandPaletteModal oldWidget) {
    super.didUpdateWidget(oldWidget);
    var shouldRefilter = false;
    if (widget.controller != oldWidget.controller) {
      oldWidget.controller.removeListener(_onControllerChanged);
      oldWidget.controller.themeManager.removeListener(_onControllerChanged);
      widget.controller.addListener(_onControllerChanged);
      widget.controller.themeManager.addListener(_onControllerChanged);
    }
    if (widget.additionalItems != oldWidget.additionalItems ||
        widget.controller != oldWidget.controller) {
      _buildItems();
      shouldRefilter = true;
    }
    if (widget.initialQuery != oldWidget.initialQuery) {
      _searchController.text = widget.initialQuery;
      shouldRefilter = true;
    }
    if (shouldRefilter) {
      _onSearchChanged();
    }
  }

  @override
  void dispose() {
    widget.controller.removeListener(_onControllerChanged);
    widget.controller.themeManager.removeListener(_onControllerChanged);
    _searchController.removeListener(_onSearchChanged);
    _searchController.dispose();
    _searchFocusNode.dispose();
    _scrollController.dispose();
    super.dispose();
  }

  void _onControllerChanged() {
    if (!mounted) return;
    _buildItems();
    _filterItems(_searchController.text, preserveSelection: true);
  }

  KeyEventResult _handleSearchKeyEvent(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;

    if (event.logicalKey == LogicalKeyboardKey.arrowDown) {
      _selectNext();
      return KeyEventResult.handled;
    }
    if (event.logicalKey == LogicalKeyboardKey.arrowUp) {
      _selectPrevious();
      return KeyEventResult.handled;
    }
    if (event.logicalKey == LogicalKeyboardKey.enter ||
        event.logicalKey == LogicalKeyboardKey.numpadEnter) {
      _executeSelected();
      return KeyEventResult.handled;
    }
    if (event.logicalKey == LogicalKeyboardKey.escape) {
      _dismiss();
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  void _onSearchChanged() {
    _filterItems(_searchController.text);
  }

  void _selectNext() {
    if (_filteredItems.isEmpty) return;
    setState(
      () => _selectedIndex = (_selectedIndex + 1) % _filteredItems.length,
    );
    _scrollToSelected();
  }

  void _selectPrevious() {
    if (_filteredItems.isEmpty) return;
    setState(() {
      _selectedIndex =
          (_selectedIndex - 1 + _filteredItems.length) % _filteredItems.length;
    });
    _scrollToSelected();
  }

  void _scrollToSelected() {
    if (!_scrollController.hasClients || _filteredItems.isEmpty) return;
    const estimatedItemHeight = 48.0;
    final target = (_selectedIndex * estimatedItemHeight).clamp(
      0.0,
      _scrollController.position.maxScrollExtent,
    );
    _scrollController.animateTo(
      target,
      duration: const Duration(milliseconds: 70),
      curve: Curves.easeOut,
    );
  }

  void _executeSelected() {
    if (_filteredItems.isEmpty) return;
    final item =
        _filteredItems[_selectedIndex.clamp(0, _filteredItems.length - 1)];
    _executeItem(item);
  }

  BuildContext? _lastNavigatorContext;

  void _executeItem(CommandPaletteItem item) {
    final nav = Navigator.maybeOf(context);
    _lastNavigatorContext = nav?.context;
    if (nav != null && nav.canPop()) {
      nav.pop();
    }
    final onExec = widget.onActionExecuted;
    if (onExec != null) {
      onExec(item);
      if (item.shortcutAction == null) {
        item.onExecute();
      }
      return;
    }
    item.onExecute();
  }

  void _dismiss() {
    final nav = Navigator.maybeOf(context);
    if (nav != null && nav.canPop()) {
      nav.pop();
    }
  }

  void _resetSearchAndSelection() {
    _searchController.clear();
    _filterItems('');
    setState(() => _selectedIndex = 0);
    if (_scrollController.hasClients) {
      _scrollController.jumpTo(0.0);
    }
  }

  void _filterItems(String query, {bool preserveSelection = false}) {
    final q = query.trim().toLowerCase();
    if (q.isEmpty) {
      setState(() {
        _filteredItems = _allItems;
        _selectedIndex =
            preserveSelection && _allItems.isNotEmpty
                ? _selectedIndex.clamp(0, _allItems.length - 1)
                : 0;
      });
      return;
    }

    final scored = <(CommandPaletteItem, int)>[];
    for (final item in _allItems) {
      final score = _scoreItem(item, q);
      if (score > 0) {
        scored.add((item, score));
      }
    }
    final hasDirectMatch = scored.any((e) => e.$2 >= 200);
    if (hasDirectMatch) {
      scored.removeWhere((e) => e.$2 < 200);
    }

    scored.sort((a, b) => b.$2.compareTo(a.$2));
    final nextItems = scored.map((e) => e.$1).toList(growable: false);

    setState(() {
      _filteredItems = nextItems;
      _selectedIndex =
          preserveSelection && nextItems.isNotEmpty
              ? _selectedIndex.clamp(0, nextItems.length - 1)
              : 0;
    });
  }

  @override
  Widget build(BuildContext context) {
    final StudioThemeScope? scope = StudioThemeScope.maybeOf(context);
    final isCompact = MediaQuery.sizeOf(context).width < 600.0;

    return ListenableBuilder(
      listenable: Listenable.merge(<Listenable?>[
        widget.controller.themeManager,
        scope?.themeManager,
      ]),
      builder: (BuildContext context, _) {
        final scopeMgrTheme = scope?.themeManager?.theme;
        final scopedTheme = scope?.theme;
        final ctrlMgrTheme = widget.controller.themeManager.theme;
        final studioTheme =
            (scopeMgrTheme != null &&
                    (scopeMgrTheme.mode == StudioThemeMode.abletonLight ||
                        scopeMgrTheme.background.computeLuminance() > 0.45 ||
                        ((scopedTheme?.background.computeLuminance() ?? 0.0) <=
                                0.45 &&
                            ctrlMgrTheme.background.computeLuminance() <=
                                0.45)))
                ? scopeMgrTheme
                : (scopedTheme != null &&
                    (scopedTheme.mode == StudioThemeMode.abletonLight ||
                        scopedTheme.background.computeLuminance() > 0.45) &&
                    ctrlMgrTheme.background.computeLuminance() <= 0.45)
                ? scopedTheme
                : (ctrlMgrTheme.mode == StudioThemeMode.abletonLight ||
                    ctrlMgrTheme.background.computeLuminance() > 0.45)
                ? ctrlMgrTheme
                : (scopedTheme ?? ctrlMgrTheme);
        final isLightMode =
            studioTheme.mode == StudioThemeMode.abletonLight ||
            studioTheme.background.computeLuminance() > 0.45;
        final activeCyan =
            isLightMode ? const Color(0xFF0369A1) : studioTheme.accentCyan;

        return StudioThemeScope(
          theme: studioTheme,
          themeManager: scope?.themeManager ?? widget.controller.themeManager,
          child: CallbackShortcuts(
            bindings: <ShortcutActivator, VoidCallback>{
              const SingleActivator(LogicalKeyboardKey.escape): _dismiss,
            },
            child: Actions(
              actions: <Type, Action<Intent>>{
                DismissIntent: CallbackAction<DismissIntent>(
                  onInvoke: (_) {
                    _dismiss();
                    return null;
                  },
                ),
              },
              child: FocusTraversalGroup(
                policy: WidgetOrderTraversalPolicy(),
                child: Center(
                  child: Material(
                    color: Colors.transparent,
                    child: Container(
                      key: const Key('command_palette_modal'),
                      constraints: const BoxConstraints(
                        maxWidth: 640.0,
                        maxHeight: 520.0,
                      ),
                      margin: EdgeInsets.symmetric(
                        horizontal: isCompact ? 14.0 : 24.0,
                        vertical: 20.0,
                      ),
                      decoration: BoxDecoration(
                        color: studioTheme.surface,
                        borderRadius: BorderRadius.circular(5.0),
                        border: Border.all(
                          color: studioTheme.border,
                          width: 0.8,
                        ),
                        boxShadow: <BoxShadow>[
                          BoxShadow(
                            color: Colors.black.withValues(
                              alpha: isLightMode ? 0.16 : 0.65,
                            ),
                            blurRadius: 28.0,
                            offset: const Offset(0, 10),
                          ),
                          BoxShadow(
                            color: activeCyan.withValues(alpha: 0.08),
                            blurRadius: 16.0,
                          ),
                        ],
                      ),
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        crossAxisAlignment: CrossAxisAlignment.stretch,
                        children: <Widget>[
                          // Top Search Bar
                          Padding(
                            padding: const EdgeInsets.fromLTRB(
                              14.0,
                              12.0,
                              14.0,
                              10.0,
                            ),
                            child: Row(
                              children: <Widget>[
                                GestureDetector(
                                  behavior: HitTestBehavior.opaque,
                                  onDoubleTap: _resetSearchAndSelection,
                                  child: Container(
                                    key: const Key(
                                      'command_palette_search_icon_badge',
                                    ),
                                    width: 28.0,
                                    height: 28.0,
                                    alignment: Alignment.center,
                                    decoration: BoxDecoration(
                                      color: Colors.transparent,
                                      borderRadius: BorderRadius.circular(5.0),
                                      border: Border.all(
                                        color: Colors.transparent,
                                        width: 0.8,
                                      ),
                                    ),
                                    child: TonaSvgIcon(
                                      TonaIcon.search,
                                      size: 15.0,
                                      color: studioTheme.secondaryText,
                                    ),
                                  ),
                                ),
                                const SizedBox(width: 10.0),
                                Expanded(
                                  child: StudioTextInputRegion(
                                    child: TextField(
                                      key: const Key(
                                        'command_palette_search_field',
                                      ),
                                      controller: _searchController,
                                      focusNode: _searchFocusNode,
                                      autofocus: true,
                                      selectionControls:
                                          EmptyTextSelectionControls(),
                                      style: TextStyle(
                                        color: studioTheme.primaryText,
                                        fontSize: 13.0,
                                        height: 1.0,
                                        fontFamily: 'Roboto',
                                        fontFeatures: const <FontFeature>[
                                          FontFeature.tabularFigures(),
                                        ],
                                      ),
                                      decoration: InputDecoration(
                                        hintText:
                                            'Search commands, devices, or #sections...',
                                        hintStyle: TextStyle(
                                          color: studioTheme.secondaryText
                                              .withValues(alpha: 0.65),
                                          fontSize: 12.5,
                                          height: 1.0,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                        ),
                                        isDense: true,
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
                                            color: activeCyan,
                                            width: 0.8,
                                          ),
                                        ),
                                      ),
                                      onSubmitted: (_) => _executeSelected(),
                                    ),
                                  ),
                                ),
                                if (_searchController
                                    .text
                                    .isNotEmpty) ...<Widget>[
                                  const SizedBox(width: 4.0),
                                  InkWell(
                                    onTap: () {
                                      _searchController.clear();
                                      _filterItems('');
                                    },
                                    borderRadius: BorderRadius.circular(5.0),
                                    child: Container(
                                      key: const Key(
                                        'command_palette_clear_search_btn',
                                      ),
                                      width: 22.0,
                                      height: 22.0,
                                      alignment: Alignment.center,
                                      decoration: BoxDecoration(
                                        color: studioTheme.panelBackground,
                                        borderRadius: BorderRadius.circular(
                                          5.0,
                                        ),
                                      ),
                                      child: TonaSvgIcon(
                                        TonaIcon.close,
                                        size: 13.0,
                                        color: studioTheme.secondaryText,
                                      ),
                                    ),
                                  ),
                                ],
                                const SizedBox(width: 6.0),
                                TonaZeroLatencyTap.ink(
                                  onTap: _dismiss,
                                  onDoubleTap: _resetSearchAndSelection,
                                  borderRadius: BorderRadius.circular(5.0),
                                  child: Container(
                                    key: const Key('command_palette_esc_badge'),
                                    height: 22.0,
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 6.5,
                                    ),
                                    decoration: BoxDecoration(
                                      color: Colors.transparent,
                                      borderRadius: BorderRadius.circular(5.0),
                                      border: Border.all(
                                        color: Colors.transparent,
                                        width: 0.8,
                                      ),
                                    ),
                                    child: Center(
                                      widthFactor: 1.0,
                                      child: Text(
                                        'Esc',
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.0,
                                          height: 1.0,
                                          fontWeight: FontWeight.w600,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                          color: studioTheme.secondaryText,
                                        ),
                                      ),
                                    ),
                                  ),
                                ),
                              ],
                            ),
                          ),

                          Divider(
                            height: 0.8,
                            thickness: 0.8,
                            color: studioTheme.divider,
                          ),

                          // Search Results List
                          Flexible(
                            child:
                                _filteredItems.isEmpty
                                    ? Container(
                                      padding: const EdgeInsets.symmetric(
                                        vertical: 40.0,
                                      ),
                                      alignment: Alignment.center,
                                      child: GestureDetector(
                                        behavior: HitTestBehavior.opaque,
                                        onDoubleTap: _resetSearchAndSelection,
                                        child: Container(
                                          key: const Key(
                                            'command_palette_empty_badge',
                                          ),
                                          height: 26.0,
                                          padding: const EdgeInsets.symmetric(
                                            horizontal: 10.0,
                                          ),
                                          decoration: BoxDecoration(
                                            color: Colors.transparent,
                                            borderRadius: BorderRadius.circular(
                                              5.0,
                                            ),
                                            border: Border.all(
                                              color: Colors.transparent,
                                              width: 0.8,
                                            ),
                                          ),
                                          child: Center(
                                            widthFactor: 1.0,
                                            child: Text(
                                              'No matching commands or devices found',
                                              style: TextStyle(
                                                fontFamily:
                                                    AppConstants.monoFontFamily,
                                                color:
                                                    studioTheme.secondaryText,
                                                fontSize: 11.5,
                                                height: 1.0,
                                                fontFeatures: const <
                                                  FontFeature
                                                >[FontFeature.tabularFigures()],
                                              ),
                                            ),
                                          ),
                                        ),
                                      ),
                                    )
                                    : SizedBox(
                                      height:
                                          math.min(_filteredItems.length, 7) *
                                              48.0 +
                                          12.0,
                                      child: ListView.builder(
                                        key: const Key('command_palette_list'),
                                        controller: _scrollController,
                                        padding: const EdgeInsets.symmetric(
                                          vertical: 6.0,
                                        ),
                                        itemExtent: 48.0,
                                        itemCount: _filteredItems.length,
                                        itemBuilder: (
                                          BuildContext ctx,
                                          int index,
                                        ) {
                                          final item = _filteredItems[index];
                                          final isSelected =
                                              index == _selectedIndex;
                                          final categoryColor =
                                              isLightMode
                                                  ? switch (item.category) {
                                                    CommandPaletteCategory
                                                        .action =>
                                                      const Color(0xFF0369A1),
                                                    CommandPaletteCategory
                                                        .dsp =>
                                                      const Color(0xFF6D28D9),
                                                    CommandPaletteCategory
                                                        .marker =>
                                                      const Color(0xFFB45309),
                                                  }
                                                  : item.category.color;

                                          return InkWell(
                                            key: Key(
                                              'command_palette_item_${item.id}',
                                            ),
                                            onTap: () => _executeItem(item),
                                            onFocusChange: (bool focused) {
                                              if (focused &&
                                                  _selectedIndex != index) {
                                                setState(
                                                  () => _selectedIndex = index,
                                                );
                                              }
                                            },
                                            onHover: (hovered) {
                                              if (hovered &&
                                                  _selectedIndex != index) {
                                                setState(
                                                  () => _selectedIndex = index,
                                                );
                                              }
                                            },
                                            child: Container(
                                              key: Key(
                                                'command_palette_item_card_${item.id}',
                                              ),
                                              margin:
                                                  const EdgeInsets.symmetric(
                                                    horizontal: 6.0,
                                                    vertical: 2.0,
                                                  ),
                                              padding:
                                                  const EdgeInsets.symmetric(
                                                    horizontal: 10.0,
                                                    vertical: 3.0,
                                                  ),
                                              decoration: BoxDecoration(
                                                color:
                                                    isSelected
                                                        ? studioTheme
                                                            .interactiveSurface
                                                        : Colors.transparent,
                                                borderRadius:
                                                    BorderRadius.circular(5.0),
                                                border: Border.all(
                                                  color: Colors.transparent,
                                                  width: 0.8,
                                                ),
                                              ),
                                              child: Row(
                                                children: <Widget>[
                                                  TonaSvgIcon(
                                                    item.icon ??
                                                        item.category.icon,
                                                    size: 17.0,
                                                    color:
                                                        isSelected
                                                            ? categoryColor
                                                            : studioTheme
                                                                .secondaryText,
                                                  ),
                                                  const SizedBox(width: 10.0),
                                                  Expanded(
                                                    child: Column(
                                                      crossAxisAlignment:
                                                          CrossAxisAlignment
                                                              .start,
                                                      mainAxisSize:
                                                          MainAxisSize.min,
                                                      children: <Widget>[
                                                        Align(
                                                          alignment:
                                                              Alignment
                                                                  .centerLeft,
                                                          child: Container(
                                                            key: Key(
                                                              'command_palette_title_badge_${item.id}',
                                                            ),
                                                            height: 18.0,
                                                            padding:
                                                                const EdgeInsets.symmetric(
                                                                  horizontal:
                                                                      5.5,
                                                                ),
                                                            decoration: BoxDecoration(
                                                              color:
                                                                  Colors
                                                                      .transparent,
                                                              borderRadius:
                                                                  BorderRadius.circular(
                                                                    5.0,
                                                                  ),
                                                              border: Border.all(
                                                                color:
                                                                    Colors
                                                                        .transparent,
                                                                width: 0.8,
                                                              ),
                                                            ),
                                                            child: Center(
                                                              widthFactor: 1.0,
                                                              child: Text(
                                                                item.title,
                                                                maxLines: 1,
                                                                overflow:
                                                                    TextOverflow
                                                                        .ellipsis,
                                                                style: TextStyle(
                                                                  fontFamily:
                                                                      AppConstants
                                                                          .monoFontFamily,
                                                                  color:
                                                                      studioTheme
                                                                          .primaryText,
                                                                  fontWeight:
                                                                      FontWeight
                                                                          .w600,
                                                                  fontSize:
                                                                      11.0,
                                                                  height: 1.0,
                                                                  fontFeatures: const <
                                                                    FontFeature
                                                                  >[
                                                                    FontFeature.tabularFigures(),
                                                                  ],
                                                                ),
                                                              ),
                                                            ),
                                                          ),
                                                        ),
                                                        if (item.subtitle !=
                                                            null)
                                                          Padding(
                                                            padding:
                                                                const EdgeInsets.only(
                                                                  top: 1.5,
                                                                ),
                                                            child: Align(
                                                              alignment:
                                                                  Alignment
                                                                      .centerLeft,
                                                              child: Container(
                                                                key: Key(
                                                                  'command_palette_subtitle_badge_${item.id}',
                                                                ),
                                                                height: 15.0,
                                                                padding:
                                                                    const EdgeInsets.symmetric(
                                                                      horizontal:
                                                                          5.0,
                                                                    ),
                                                                decoration: BoxDecoration(
                                                                  color:
                                                                      Colors
                                                                          .transparent,
                                                                  borderRadius:
                                                                      BorderRadius.circular(
                                                                        5.0,
                                                                      ),
                                                                  border: Border.all(
                                                                    color:
                                                                        Colors
                                                                            .transparent,
                                                                    width: 0.8,
                                                                  ),
                                                                ),
                                                                child: Center(
                                                                  widthFactor:
                                                                      1.0,
                                                                  child: Text(
                                                                    item.subtitle ??
                                                                        '',
                                                                    style: TextStyle(
                                                                      fontFamily:
                                                                          AppConstants
                                                                              .monoFontFamily,
                                                                      color:
                                                                          studioTheme
                                                                              .secondaryText,
                                                                      fontSize:
                                                                          10.0,
                                                                      height:
                                                                          1.0,
                                                                      fontFeatures: const <
                                                                        FontFeature
                                                                      >[
                                                                        FontFeature.tabularFigures(),
                                                                      ],
                                                                    ),
                                                                    maxLines: 1,
                                                                    overflow:
                                                                        TextOverflow
                                                                            .ellipsis,
                                                                  ),
                                                                ),
                                                              ),
                                                            ),
                                                          ),
                                                      ],
                                                    ),
                                                  ),
                                                  if (item.category !=
                                                          CommandPaletteCategory
                                                              .action &&
                                                      (MediaQuery.sizeOf(
                                                                context,
                                                              ).width >=
                                                              520.0 ||
                                                          (item.shortcutBadge ??
                                                                  '')
                                                              .isEmpty)) ...<
                                                    Widget
                                                  >[
                                                    const SizedBox(width: 8.0),
                                                    GestureDetector(
                                                      behavior:
                                                          HitTestBehavior
                                                              .opaque,
                                                      onDoubleTap: () {
                                                        final catQuery =
                                                            item
                                                                .category
                                                                .displayName
                                                                .toLowerCase();
                                                        final nextQuery =
                                                            _searchController
                                                                        .text
                                                                        .trim()
                                                                        .toLowerCase() ==
                                                                    catQuery
                                                                ? ''
                                                                : item
                                                                    .category
                                                                    .displayName;
                                                        _searchController.text =
                                                            nextQuery;
                                                        _filterItems(nextQuery);
                                                      },
                                                      child: Container(
                                                        key: Key(
                                                          'command_palette_category_badge_${item.id}',
                                                        ),
                                                        height: 22.0,
                                                        padding:
                                                            const EdgeInsets.symmetric(
                                                              horizontal: 6.5,
                                                            ),
                                                        decoration: BoxDecoration(
                                                          color:
                                                              Colors
                                                                  .transparent,
                                                          borderRadius:
                                                              BorderRadius.circular(
                                                                5.0,
                                                              ),
                                                          border: Border.all(
                                                            color:
                                                                Colors
                                                                    .transparent,
                                                            width: 0.8,
                                                          ),
                                                        ),
                                                        child: Center(
                                                          widthFactor: 1.0,
                                                          child: Text(
                                                            item
                                                                .category
                                                                .displayName,
                                                            style: TextStyle(
                                                              fontFamily:
                                                                  AppConstants
                                                                      .monoFontFamily,
                                                              color:
                                                                  categoryColor,
                                                              fontSize: 10.0,
                                                              height: 1.0,
                                                              fontWeight:
                                                                  FontWeight
                                                                      .w600,
                                                              fontFeatures: const <
                                                                FontFeature
                                                              >[
                                                                FontFeature.tabularFigures(),
                                                              ],
                                                            ),
                                                          ),
                                                        ),
                                                      ),
                                                    ),
                                                  ],
                                                  if ((item.shortcutBadge ?? '')
                                                      .isNotEmpty) ...<Widget>[
                                                    const SizedBox(width: 6.0),
                                                    GestureDetector(
                                                      behavior:
                                                          HitTestBehavior
                                                              .opaque,
                                                      onDoubleTap:
                                                          () => _executeItem(
                                                            item,
                                                          ),
                                                      child: Container(
                                                        key: Key(
                                                          'command_palette_shortcut_badge_${item.id}',
                                                        ),
                                                        height: 22.0,
                                                        padding:
                                                            const EdgeInsets.symmetric(
                                                              horizontal: 6.5,
                                                            ),
                                                        decoration: BoxDecoration(
                                                          color:
                                                              Colors
                                                                  .transparent,
                                                          borderRadius:
                                                              BorderRadius.circular(
                                                                5.0,
                                                              ),
                                                          border: Border.all(
                                                            color:
                                                                Colors
                                                                    .transparent,
                                                            width: 0.8,
                                                          ),
                                                        ),
                                                        child: Center(
                                                          widthFactor: 1.0,
                                                          child: Text(
                                                            item.shortcutBadge ??
                                                                '',
                                                            style: TextStyle(
                                                              fontFamily:
                                                                  AppConstants
                                                                      .monoFontFamily,
                                                              fontSize: 10.0,
                                                              height: 1.0,
                                                              fontWeight:
                                                                  FontWeight
                                                                      .w600,
                                                              color:
                                                                  isSelected
                                                                      ? activeCyan
                                                                      : studioTheme
                                                                          .secondaryText,
                                                              fontFeatures: const <
                                                                FontFeature
                                                              >[
                                                                FontFeature.tabularFigures(),
                                                              ],
                                                            ),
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
                                    ),
                          ),

                          Divider(
                            height: 0.8,
                            thickness: 0.8,
                            color: studioTheme.divider,
                          ),

                          // Bottom Status Bar
                          Padding(
                            padding: const EdgeInsets.symmetric(
                              horizontal: 14.0,
                              vertical: 7.0,
                            ),
                            child: Row(
                              mainAxisAlignment: MainAxisAlignment.spaceBetween,
                              children: <Widget>[
                                GestureDetector(
                                  behavior: HitTestBehavior.opaque,
                                  onDoubleTap: _resetSearchAndSelection,
                                  child: Container(
                                    key: const Key(
                                      'command_palette_results_count_badge',
                                    ),
                                    height: 18.0,
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 6.0,
                                    ),
                                    decoration: BoxDecoration(
                                      color: Colors.transparent,
                                      borderRadius: BorderRadius.circular(5.0),
                                      border: Border.all(
                                        color: Colors.transparent,
                                        width: 0.8,
                                      ),
                                    ),
                                    child: Center(
                                      widthFactor: 1.0,
                                      child: Text(
                                        '${_filteredItems.length} result${_filteredItems.length == 1 ? '' : 's'}',
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.0,
                                          height: 1.0,
                                          fontWeight: FontWeight.w600,
                                          color: studioTheme.secondaryText,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                        ),
                                      ),
                                    ),
                                  ),
                                ),
                                GestureDetector(
                                  behavior: HitTestBehavior.opaque,
                                  onDoubleTap: _resetSearchAndSelection,
                                  child: Container(
                                    key: const Key(
                                      'command_palette_footer_hints_badge',
                                    ),
                                    height: 18.0,
                                    padding: const EdgeInsets.symmetric(
                                      horizontal: 6.0,
                                    ),
                                    decoration: BoxDecoration(
                                      color: Colors.transparent,
                                      borderRadius: BorderRadius.circular(5.0),
                                      border: Border.all(
                                        color: Colors.transparent,
                                        width: 0.8,
                                      ),
                                    ),
                                    child: Center(
                                      widthFactor: 1.0,
                                      child: Text(
                                        MediaQuery.sizeOf(context).width < 480.0
                                            ? 'Up/Down · Enter · Esc'
                                            : 'Up/Down Navigate · Enter Execute · Esc Close',
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.0,
                                          height: 1.0,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                          fontWeight: FontWeight.w600,
                                          color: studioTheme.secondaryText
                                              .withValues(alpha: 0.85),
                                        ),
                                      ),
                                    ),
                                  ),
                                ),
                              ],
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

extension on StudioThemeData {
  Color get panelBackground => background;
}
