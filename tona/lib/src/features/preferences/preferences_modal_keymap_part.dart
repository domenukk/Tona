part of 'preferences_modal.dart';

extension _PreferencesModalKeymapTabExt on _PreferencesModalState {
  void _applyKeymapProfile(KeymapProfile profile) {
    updateState(() {
      _keymapEngine.setProfile(profile);
      widget.controller?.keymapController.setDawPreset(
        profile == KeymapProfile.bitwig
            ? DawKeymapPreset.bitwig
            : (profile == KeymapProfile.ableton
                ? DawKeymapPreset.ableton
                : DawKeymapPreset.defaultPreset),
      );
      _updatePrefs(
        _prefs.copyWith(
          user: _prefs.user.copyWith(keymapProfile: profile.displayName),
          display: _prefs.display.copyWith(keymapProfile: profile.displayName),
        ),
      );
    });
  }

  void _resetKeymapActionToProfileDefault(StudioShortcutAction action) {
    updateState(() {
      final activeProfile = _keymapEngine.activeProfile;
      final currentChord = _keymapEngine.actionToBinding[action];
      if (currentChord != null && currentChord != 'Unbound') {
        _keymapEngine.unbindShortcut(currentChord);
        widget.controller?.keymapController.unbindShortcut(currentChord);
      }
      final updatedCustom = Map<String, String>.from(
        _prefs.user.customKeyBindings,
      )..remove(action.actionId);
      if (action == StudioShortcutAction.splitAtPlayhead) {
        updatedCustom.remove('split_clip');
      }
      _keymapEngine.setProfile(activeProfile);
      widget.controller?.keymapController.setProfile(activeProfile.toPreset);
      for (final entry in updatedCustom.entries) {
        final act =
            StudioShortcutAction.fromActionId(entry.key) ??
            (entry.key == 'split_clip'
                ? StudioShortcutAction.splitAtPlayhead
                : null);
        if (act != null && entry.value.trim().isNotEmpty) {
          _keymapEngine.bindShortcut(entry.value.trim(), act, notify: false);
          widget.controller?.keymapController.bindShortcut(
            entry.value.trim(),
            act,
            notify: false,
          );
        }
      }
      _prefs = _prefs.copyWith(
        user: _prefs.user.copyWith(customKeyBindings: updatedCustom),
      );
    });
  }

  Widget _buildKeymapProfileChip({
    required Key key,
    required String label,
    required bool selected,
    required VoidCallback onTap,
    required VoidCallback onDoubleTap,
  }) {
    final studioTheme = _studioTheme;
    final isLight =
        studioTheme.mode == StudioThemeMode.abletonLight ||
        studioTheme.background.computeLuminance() > 0.45;
    final selectedFill = Color.alphaBlend(
      _activeCyan.withValues(alpha: isLight ? 0.18 : 0.26),
      studioTheme.card,
    );
    return ChoiceChip(
      key: key,
      label: Text(label),
      selected: selected,
      showCheckmark: true,
      visualDensity: VisualDensity.compact,
      materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
      labelPadding: const EdgeInsets.symmetric(horizontal: 2.0),
      padding: const EdgeInsets.symmetric(horizontal: 4.0, vertical: 2.0),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(5.0)),
      surfaceTintColor: Colors.transparent,
      selectedColor: selectedFill,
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
        color: selected ? _activeCyan : studioTheme.secondaryText,
        fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
      ),
      onSelected:
          (bool _) =>
              _bindTapWithDoubleTap(
                'keymap_chip_$key',
                onTap: onTap,
                onDoubleTap: onDoubleTap,
              )(),
    );
  }

  Widget _buildKeymapActionBadge({
    required Key key,
    required String text,
    required Color color,
    required double fontSize,
    required FontWeight fontWeight,
    required VoidCallback onDoubleTap,
  }) => GestureDetector(
    behavior: HitTestBehavior.opaque,
    onDoubleTap: onDoubleTap,
    child: Container(
      key: key,
      height: 24.0,
      padding: const EdgeInsets.symmetric(horizontal: 8.0),
      decoration: _kPrefTransparentBadgeDeco,
      child: Center(
        widthFactor: 1.0,
        child: Text(
          text,
          overflow: TextOverflow.ellipsis,
          style: TextStyle(
            fontFamily: AppConstants.monoFontFamily,
            fontSize: fontSize,
            height: 1.0,
            color: color,
            fontWeight: fontWeight,
            fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
          ),
        ),
      ),
    ),
  );

  Widget _buildKeymapTab() {
    final activeProfile = _keymapEngine.activeProfile;
    final conflicts = _keymapEngine.detectAllConflicts();
    final actionToChord = _keymapEngine.actionToBinding;
    final conflictErrColor =
        (_studioTheme.mode == StudioThemeMode.abletonLight ||
                _studioTheme.background.computeLuminance() > 0.45)
            ? const Color(0xFFB91C1C)
            : AppConstants.statusError;

    return ListView(
      padding: const EdgeInsets.only(bottom: 20.0),
      children: <Widget>[
        _buildSectionTitle('DAW Keymap Profiles & Shortcut Bindings'),
        const SizedBox(height: 4),
        Row(
          key: const Key('pref_keymap_profile_dropdown'),
          children: <Widget>[
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: () => _applyKeymapProfile(KeymapProfile.ableton),
              child: Container(
                key: const Key('pref_dropdown_label_badge_Keymap Profile'),
                height: 28.0,
                padding: const EdgeInsets.symmetric(horizontal: 8.0),
                decoration: _kPrefTransparentBadgeDeco,
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    'Keymap Profile',
                    style: TextStyle(
                      fontFamily: AppConstants.monoFontFamily,
                      fontSize: 11.5,
                      height: 1.0,
                      color: _studioTheme.primaryText,
                      fontFeatures: const <FontFeature>[
                        FontFeature.tabularFigures(),
                      ],
                    ),
                  ),
                ),
              ),
            ),
            const SizedBox(width: 12),
            Expanded(
              child: Wrap(
                spacing: 8,
                runSpacing: 6,
                children:
                    KeymapProfile.values.map((KeymapProfile p) {
                      return _buildKeymapProfileChip(
                        key: Key('pref_keymap_preset_${p.displayName}'),
                        label: p.displayName,
                        selected: activeProfile == p,
                        onTap: () => _applyKeymapProfile(p),
                        onDoubleTap:
                            () => _applyKeymapProfile(KeymapProfile.ableton),
                      );
                    }).toList(),
              ),
            ),
          ],
        ),
        if (conflicts.isNotEmpty) ...<Widget>[
          const SizedBox(height: 6),
          Container(
            key: const Key('pref_keymap_conflict_warning'),
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
            decoration: BoxDecoration(
              color: conflictErrColor.withValues(alpha: 0.16),
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: conflictErrColor, width: 0.8),
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    TonaSvgIcon(
                      TonaIcon.warning,
                      size: 16,
                      color: conflictErrColor,
                    ),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Align(
                        alignment: Alignment.centerLeft,
                        child: GestureDetector(
                          behavior: HitTestBehavior.opaque,
                          onDoubleTap:
                              () => _applyKeymapProfile(
                                _keymapEngine.activeProfile,
                              ),
                          child: Container(
                            key: const Key('pref_keymap_conflict_title_badge'),
                            height: 20.0,
                            padding: const EdgeInsets.symmetric(
                              horizontal: 6.0,
                            ),
                            decoration: _kPrefTransparentBadgeDeco,
                            child: Center(
                              widthFactor: 1.0,
                              child: Text(
                                'Shortcut Conflict Warning (${conflicts.length} duplicate bindings)',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontSize: 11.0,
                                  height: 1.0,
                                  fontWeight: FontWeight.w700,
                                  color: conflictErrColor,
                                  fontFeatures: const <FontFeature>[
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 6),
                ...conflicts.map(
                  (c) => Padding(
                    padding: const EdgeInsets.only(top: 3),
                    child: Align(
                      alignment: Alignment.centerLeft,
                      child: Container(
                        key: Key('pref_keymap_conflict_msg_badge_${c.chord}'),
                        height: 18.0,
                        padding: const EdgeInsets.symmetric(horizontal: 6.0),
                        decoration: _kPrefTransparentBadgeDeco,
                        child: Center(
                          widthFactor: 1.0,
                          child: Text(
                            '• ${c.message}',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontSize: 10.5,
                              height: 1.0,
                              fontFamily: AppConstants.monoFontFamily,
                              color: _studioTheme.primaryText,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
              ],
            ),
          ),
        ],
        const SizedBox(height: 4),
        ...StudioShortcutCategory.values.map((StudioShortcutCategory category) {
          final categoryActions =
              StudioShortcutAction.values
                  .where((a) => a.category == category)
                  .toList();
          if (categoryActions.isEmpty) return const SizedBox.shrink();
          return Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              const SizedBox(height: 4),
              _buildSectionHeader(category.displayName),
              const SizedBox(height: 2),
              ...categoryActions.map((StudioShortcutAction action) {
                final currentChord = actionToChord[action] ?? 'Unbound';
                final displayChord =
                    currentChord == 'Unbound'
                        ? 'Unbound'
                        : formatShortcutBadge(currentChord);
                return Padding(
                  padding: const EdgeInsets.symmetric(vertical: 1.0),
                  child: Row(
                    children: <Widget>[
                      Expanded(
                        flex: 5,
                        child: Align(
                          alignment: Alignment.centerLeft,
                          child: _buildKeymapActionBadge(
                            key: Key('pref_keymap_label_badge_${action.name}'),
                            text: action.label,
                            color: _studioTheme.primaryText,
                            fontSize: 11.5,
                            fontWeight: FontWeight.w500,
                            onDoubleTap:
                                () =>
                                    _resetKeymapActionToProfileDefault(action),
                          ),
                        ),
                      ),
                      SizedBox(
                        key:
                            action == StudioShortcutAction.playStop
                                ? const Key('pref_keymap_action_playPause')
                                : null,
                        height: 24.0,
                        child: _buildKeymapActionBadge(
                          key: Key('pref_keymap_action_${action.name}'),
                          text: displayChord,
                          color:
                              _keymapEngine.customActionBindings.containsKey(
                                    action.actionId,
                                  )
                                  ? _activeCyan
                                  : _studioTheme.secondaryText,
                          fontSize: 11.0,
                          fontWeight: FontWeight.w600,
                          onDoubleTap:
                              () => _resetKeymapActionToProfileDefault(action),
                        ),
                      ),
                      const SizedBox(width: 8),
                      SizedBox(
                        key:
                            action == StudioShortcutAction.playStop
                                ? const Key('pref_keymap_rebind_playPause')
                                : null,
                        width: 24.0,
                        height: 24.0,
                        child: Tooltip(
                          message: 'Rebind shortcut',
                          child: InkWell(
                            borderRadius: BorderRadius.circular(5.0),
                            onTap: () => _showRebindDialog(action),
                            child: Container(
                              key: Key('pref_keymap_rebind_${action.name}'),
                              width: 24.0,
                              height: 24.0,
                              alignment: Alignment.center,
                              decoration: BoxDecoration(
                                color: _studioTheme.card,
                                borderRadius: BorderRadius.circular(5.0),
                              ),
                              child: TonaSvgIcon(
                                TonaIcon.edit,
                                size: 13,
                                color: _studioTheme.secondaryText,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ],
                  ),
                );
              }),
            ],
          );
        }),
      ],
    );
  }

  void _showRebindDialog(StudioShortcutAction action) {
    if (Navigator.maybeOf(context) == null) return;
    final textController = TextEditingController();
    final isLightMode =
        _studioTheme.mode == StudioThemeMode.abletonLight ||
        _studioTheme.background.computeLuminance() > 0.45;
    final fgOnCyan = isLightMode ? Colors.white : Colors.black;
    final defaultBorder = OutlineInputBorder(
      borderRadius: BorderRadius.circular(5.0),
      borderSide: BorderSide.none,
    );
    void commitRebind(BuildContext dialogCtx) {
      final newChord = textController.text.trim();
      if (newChord.isNotEmpty) {
        final normalizedChord = KeymapController.normalizeChord(newChord);
        updateState(() {
          _keymapEngine.bindShortcut(normalizedChord, action);
          widget.controller?.keymapController.bindCustomShortcut(
            normalizedChord,
            action,
          );
          _prefs = _prefs.copyWith(
            user: _prefs.user.copyWith(
              customKeyBindings: <String, String>{
                ..._prefs.user.customKeyBindings,
                action.actionId: normalizedChord,
              },
            ),
          );
        });
      }
      Navigator.maybeOf(dialogCtx)?.maybePop();
    }

    final scopedTm =
        StudioThemeScope.maybeOf(context)?.themeManager ??
        widget.controller?.themeManager;
    unawaited(
      showDialog<void>(
        context: context,
        builder:
            (BuildContext ctx) => StudioThemeScope(
              theme: _studioTheme,
              themeManager: scopedTm,
              child: AlertDialog(
                backgroundColor: _studioTheme.surface,
                surfaceTintColor: Colors.transparent,
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(10.0),
                  side: BorderSide.none,
                ),
                title: Align(
                  alignment: Alignment.centerLeft,
                  child: GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap: textController.clear,
                    child: Container(
                      key: const Key('pref_keymap_rebind_title_badge'),
                      height: 26.0,
                      padding: const EdgeInsets.symmetric(horizontal: 8.0),
                      decoration: _kPrefTransparentBadgeDeco,
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          'Rebind ${action.label}',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 12.0,
                            height: 1.0,
                            fontWeight: FontWeight.w700,
                            color: _studioTheme.primaryText,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
                content: SizedBox(
                  width: 296.0,
                  child: StudioTextInputRegion(
                    child: TextField(
                      key: const Key('pref_keymap_rebind_input'),
                      controller: textController,
                      selectionControls: EmptyTextSelectionControls(),
                      autofocus: true,
                      onSubmitted: (_) => commitRebind(ctx),
                      style: TextStyle(
                        fontSize: 12.0,
                        color: _studioTheme.primaryText,
                        fontFamily: AppConstants.monoFontFamily,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                      decoration: InputDecoration(
                        labelText: 'Key Chord (e.g. Space, Cmd+E, B)',
                        labelStyle: TextStyle(
                          fontSize: 10.5,
                          color: _studioTheme.secondaryText,
                          fontFeatures: const <FontFeature>[
                            FontFeature.tabularFigures(),
                          ],
                        ),
                        isDense: true,
                        filled: true,
                        fillColor: _studioTheme.background,
                        contentPadding: const EdgeInsets.symmetric(
                          horizontal: 10.0,
                          vertical: 9.0,
                        ),
                        border: defaultBorder,
                        enabledBorder: defaultBorder,
                        focusedBorder: OutlineInputBorder(
                          borderRadius: BorderRadius.circular(5.0),
                          borderSide: BorderSide(
                            color: _activeCyan,
                            width: 0.8,
                          ),
                        ),
                      ),
                    ),
                  ),
                ),
                actions: <Widget>[
                  TextButton(
                    key: const Key('pref_keymap_rebind_cancel_btn'),
                    onPressed: () => Navigator.maybeOf(ctx)?.maybePop(),
                    style: TextButton.styleFrom(
                      foregroundColor: _studioTheme.secondaryText,
                      backgroundColor: _studioTheme.card,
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
                        fontSize: 11.5,
                        color: _studioTheme.secondaryText,
                        height: 1.0,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ),
                  ElevatedButton(
                    key: const Key('pref_keymap_rebind_confirm_btn'),
                    style: ElevatedButton.styleFrom(
                      backgroundColor: _activeCyan,
                      foregroundColor: fgOnCyan,
                      tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                      visualDensity: VisualDensity.compact,
                      shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(5.0),
                        side: BorderSide(color: _activeCyan, width: 0.8),
                      ),
                    ),
                    onPressed: () => commitRebind(ctx),
                    child: Text(
                      'Bind',
                      style: TextStyle(
                        fontSize: 12.0,
                        height: 1.0,
                        fontWeight: FontWeight.w700,
                        color: fgOnCyan,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                    ),
                  ),
                ],
              ),
            ),
      ).whenComplete(() {
        WidgetsBinding.instance.addPostFrameCallback(
          (_) => textController.dispose(),
        );
      }),
    );
  }
}
