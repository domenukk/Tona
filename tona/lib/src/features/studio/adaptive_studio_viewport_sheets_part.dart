part of 'adaptive_studio_viewport.dart';

extension _AdaptiveStudioViewportSheetsExt on _AdaptiveStudioViewportState {
  void _openMobileRightDockSheet(BuildContext context, RightDockTab tab) {
    final ctrl = widget.controller;
    final studioTheme = _resolveMobileViewportTheme(context, ctrl);
    final scopedMgr =
        StudioThemeScope.maybeOf(context)?.themeManager ?? ctrl.themeManager;
    ctrl.dockingEngine.openRightDock(tab);
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      backgroundColor: studioTheme.surface,
      shape: RoundedRectangleBorder(
        borderRadius: const BorderRadius.vertical(top: Radius.circular(16)),
        side: BorderSide(color: studioTheme.divider, width: 0.8),
      ),
      builder:
          (BuildContext ctx) => ListenableBuilder(
            listenable: Listenable.merge(<Listenable?>[
              ctrl.themeManager,
              scopedMgr,
            ]),
            builder:
                (BuildContext ctx, _) => StudioThemeScope(
                  theme: _resolveMobileViewportTheme(context, ctrl),
                  themeManager: scopedMgr,
                  child: SizedBox(
                    height: MediaQuery.sizeOf(ctx).height * 0.78,
                    child: LiveStudioRightInspector(
                      controller: ctrl,
                      initialTab: tab,
                      onClose: () => Navigator.of(ctx).pop(),
                    ),
                  ),
                ),
          ),
    );
  }

  void _showMobileMoreSheet(BuildContext context) {
    final ctrl = widget.controller;
    final studioTheme = _resolveMobileViewportTheme(context, ctrl);
    final scopedMgr =
        StudioThemeScope.maybeOf(context)?.themeManager ?? ctrl.themeManager;
    void openScopedDialog(Widget dialog) => showDialog<void>(
      context: context,
      builder:
          (BuildContext ctx) => StudioThemeScope(
            theme: _resolveMobileViewportTheme(context, ctrl),
            themeManager: scopedMgr,
            child: dialog,
          ),
    );
    final items = <
      ({Key key, TonaIcon icon, String label, VoidCallback onTap})
    >[
      (
        key: const Key('mobile_more_sheet_code'),
        icon: TonaIcon.code,
        label: _isMobileCodeViewOpen ? 'Close Code Editor' : 'Code Editor',
        onTap: () {
          _refreshViewportState(() {
            _isMobileCodeViewOpen = !_isMobileCodeViewOpen;
            if (_isMobileCodeViewOpen) {
              _isMobileDeviceDrawerOpen = false;
              final sel =
                  ctrl.selectedArrangementTrackId ?? ctrl.selectedInstrumentId;
              final lanePath =
                  sel != null && sel.isNotEmpty
                      ? 'tracks/$sel.tona'
                      : 'main.tona';
              ctrl.selectTrackFile(
                ctrl.workspaceTrackFiles.contains(lanePath)
                    ? lanePath
                    : 'main.tona',
                syncTrackSelection: false,
              );
            }
          });
        },
      ),
      (
        key: const Key('mobile_more_sheet_import_sample'),
        icon: TonaIcon.waveform,
        label: 'Import Sample',
        onTap: () async {
          final sampleName = await ctrl.uploadAndLoadSampleFile();
          if (sampleName != null && mounted) {
            _refreshViewportState(() {
              _isMobileCodeViewOpen = false;
              _compactSurface = CompactThumbSurface.pattern;
            });
            ctrl.selectWorkbenchTab(StudioWorkbenchTab.samplerChops);
          }
        },
      ),
      (
        key: const Key('mobile_more_sheet_export'),
        icon: TonaIcon.download,
        label: 'Export',
        onTap:
            () => PreferencesModal.show(
              context,
              currentPreferences: ctrl.preferencesData,
              onSavePreferences: ctrl.updatePreferences,
              controller: ctrl,
              initialTabName: 'workspace',
            ),
      ),
      (
        key: const Key('mobile_more_sheet_ai'),
        icon: TonaIcon.sparkles,
        label: 'AI Co-Producer',
        onTap: () {
          if (!ctrl.coProducerDrawerOpen) {
            ctrl.toggleCoProducerDrawer();
          }
          _openMobileRightDockSheet(context, RightDockTab.ai);
        },
      ),
      (
        key: const Key('mobile_more_sheet_collab'),
        icon: TonaIcon.shareNodes,
        label: 'Collab / Share',
        onTap: () {
          ctrl.createOrCopyShareSessionLink();
          openScopedDialog(CollabSessionDialog(controller: ctrl));
        },
      ),
      (
        key: const Key('mobile_more_sheet_history'),
        icon: TonaIcon.gitFork,
        label: 'History',
        onTap: () => _openMobileRightDockSheet(context, RightDockTab.history),
      ),
      (
        key: const Key('mobile_more_sheet_new_song'),
        icon: TonaIcon.add,
        label: 'New Song',
        onTap:
            () => unawaited(
              ctrl.createNewProject(
                title: 'Untitled Song',
                initialScript: AppConstants.emptySongScript,
              ),
            ),
      ),
      (
        key: const Key('mobile_more_sheet_projects'),
        icon: TonaIcon.musicLibrary,
        label: 'Songs',
        onTap: () => ProjectManagerDialog.show(context, ctrl),
      ),
      (
        key: const Key('mobile_more_sheet_presets'),
        icon: TonaIcon.folderPresets,
        label: 'Presets',
        onTap: () => openScopedDialog(PresetBrowserDialog(controller: ctrl)),
      ),
      (
        key: const Key('mobile_more_sheet_preferences'),
        icon: TonaIcon.settings,
        label: 'Preferences',
        onTap:
            () => PreferencesModal.show(
              context,
              currentPreferences: ctrl.preferencesData,
              onSavePreferences: ctrl.updatePreferences,
              controller: ctrl,
            ),
      ),
    ];
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: studioTheme.surface,
      shape: RoundedRectangleBorder(
        borderRadius: const BorderRadius.vertical(top: Radius.circular(16)),
        side: BorderSide(color: studioTheme.divider, width: 0.8),
      ),
      builder:
          (BuildContext sheetCtx) => ListenableBuilder(
            listenable: Listenable.merge(<Listenable?>[
              ctrl.themeManager,
              scopedMgr,
            ]),
            builder: (BuildContext sheetCtx, _) {
              final activeTheme = _resolveMobileViewportTheme(context, ctrl);
              return StudioThemeScope(
                theme: activeTheme,
                themeManager: scopedMgr,
                child: SafeArea(
                  child: SingleChildScrollView(
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 14,
                        vertical: 10,
                      ),
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          _buildDeviceDrawerHandle(),
                          for (final item in items)
                            Container(
                              key: Key('mobile_more_sheet_card_${item.label}'),
                              margin: const EdgeInsets.only(bottom: 4.0),
                              decoration: _transparentBadgeDecoration(),
                              child: Material(
                                type: MaterialType.transparency,
                                child: ListTile(
                                  key: item.key,
                                  dense: true,
                                  leading: TonaSvgIcon(
                                    item.icon,
                                    size: 16,
                                    color: activeTheme.secondaryText,
                                  ),
                                  title: Align(
                                    alignment: Alignment.centerLeft,
                                    child: Container(
                                      key: Key(
                                        'mobile_more_sheet_badge_${item.label}',
                                      ),
                                      height: 20.0,
                                      padding: const EdgeInsets.symmetric(
                                        horizontal: 6.0,
                                      ),
                                      decoration: _transparentBadgeDecoration(),
                                      child: Center(
                                        widthFactor: 1.0,
                                        child: Text(
                                          item.label,
                                          style: _monoBadgeTextStyle(
                                            activeTheme.primaryText,
                                            fontSize: 11.0,
                                          ),
                                        ),
                                      ),
                                    ),
                                  ),
                                  onTap: () {
                                    Navigator.of(sheetCtx).pop();
                                    item.onTap();
                                  },
                                ),
                              ),
                            ),
                        ],
                      ),
                    ),
                  ),
                ),
              );
            },
          ),
    );
  }

  Widget _buildMobileDeviceDrawerSheet() {
    final ctrl = widget.controller;
    final studioTheme = _resolveMobileViewportTheme(context, ctrl);
    return Positioned.fill(
      child: GestureDetector(
        onTap:
            () =>
                _refreshViewportState(() => _isMobileDeviceDrawerOpen = false),
        child: Container(
          color: Colors.black.withValues(alpha: 0.60),
          child: Align(
            alignment: Alignment.bottomCenter,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onTap: () => FocusScope.of(context).unfocus(),
              child: Material(
                color: Colors.transparent,
                child: Container(
                  key: const Key('mobile_device_drawer_sheet'),
                  height: 540,
                  width: double.infinity,
                  decoration: BoxDecoration(
                    color: studioTheme.surface,
                    borderRadius: const BorderRadius.vertical(
                      top: Radius.circular(16),
                    ),
                    border: Border(
                      top: BorderSide(color: studioTheme.divider, width: 0.8),
                    ),
                  ),
                  child: AnimatedBuilder(
                    animation: Listenable.merge(<Listenable?>[
                      ctrl,
                      ctrl.themeManager,
                      StudioThemeScope.maybeOf(context)?.themeManager,
                    ]),
                    builder:
                        (BuildContext context, _) => Column(
                          children: <Widget>[
                            _buildDeviceDrawerHandle(),
                            Padding(
                              padding: const EdgeInsets.symmetric(
                                horizontal: 14,
                                vertical: 8,
                              ),
                              child: Row(
                                children: <Widget>[
                                  GestureDetector(
                                    behavior: HitTestBehavior.opaque,
                                    onDoubleTap: () {
                                      final selTrack =
                                          ctrl.selectedArrangementTrackId ??
                                          ctrl.selectedInstrumentId;
                                      _bodeCurveLiveNotifier.value = (
                                        1000.0,
                                        0.30,
                                      );
                                      ctrl.resetMobileSynthParameters(
                                        trackId: selTrack,
                                      );
                                    },
                                    child: Container(
                                      key: const Key(
                                        'mobile_device_drawer_title_badge',
                                      ),
                                      height: 22.0,
                                      padding: const EdgeInsets.symmetric(
                                        horizontal: 7.0,
                                      ),
                                      decoration: _transparentBadgeDecoration(),
                                      child: Center(
                                        widthFactor: 1.0,
                                        child: Row(
                                          mainAxisSize: MainAxisSize.min,
                                          children: <Widget>[
                                            TonaSvgIcon(
                                              TonaIcon.sliders,
                                              size: 13,
                                              color: studioTheme.secondaryText,
                                            ),
                                            const SizedBox(width: 5),
                                            Text(
                                              'Device Chain',
                                              style: _monoBadgeTextStyle(
                                                studioTheme.primaryText,
                                                fontSize: 10.5,
                                              ),
                                            ),
                                          ],
                                        ),
                                      ),
                                    ),
                                  ),
                                  const SizedBox(width: 8),
                                  Flexible(
                                    child: GestureDetector(
                                      behavior: HitTestBehavior.opaque,
                                      onDoubleTap: () {
                                        final firstId =
                                            ctrl
                                                .arrangementTrackStrips
                                                .firstOrNull
                                                ?.trackId ??
                                            ctrl
                                                .lens
                                                .instruments
                                                .firstOrNull
                                                ?.instrumentId;
                                        if (firstId != null) {
                                          ctrl.selectInstrument(firstId);
                                        }
                                      },
                                      child: Container(
                                        key: const Key(
                                          'mobile_device_drawer_track_badge',
                                        ),
                                        height: 22.0,
                                        padding: const EdgeInsets.symmetric(
                                          horizontal: 7.0,
                                        ),
                                        decoration:
                                            _transparentBadgeDecoration(),
                                        child: Center(
                                          widthFactor: 1.0,
                                          child: Text(
                                            'Track: ${ctrl.selectedArrangementTrackId ?? ctrl.selectedInstrumentId ?? ctrl.lens.instruments.firstOrNull?.instrumentId ?? "-"}',
                                            maxLines: 1,
                                            overflow: TextOverflow.ellipsis,
                                            style: _monoBadgeTextStyle(
                                              studioTheme.secondaryText,
                                            ),
                                          ),
                                        ),
                                      ),
                                    ),
                                  ),
                                ],
                              ),
                            ),
                            Divider(
                              color: studioTheme.divider,
                              height: 0.8,
                              thickness: 0.8,
                            ),
                            Expanded(
                              child: ValueListenableBuilder<DevicesSlice?>(
                                valueListenable:
                                    ctrl.store.devicesSliceNotifier,
                                builder: (
                                  BuildContext context,
                                  DevicesSlice? devicesSlice,
                                  Widget? _,
                                ) {
                                  final selectedTrackStr =
                                      ctrl.selectedArrangementTrackId ??
                                      ctrl.selectedInstrumentId;
                                  final trackId =
                                      selectedTrackStr != null
                                          ? ctrl.resolveTrackIdForDevice(
                                            selectedTrackStr,
                                          )
                                          : (devicesSlice
                                                  ?.trackDevices
                                                  .firstOrNull
                                                  ?.trackId ??
                                              const TrackId(1));
                                  final trackEntry =
                                      devicesSlice?.trackDevices
                                          .where(
                                            (TrackDevicesEntry t) =>
                                                t.trackId == trackId,
                                          )
                                          .firstOrNull ??
                                      (selectedTrackStr == null
                                          ? devicesSlice
                                              ?.trackDevices
                                              .firstOrNull
                                          : null);
                                  final devices =
                                      trackEntry?.devices ??
                                      const <DeviceEntry>[];
                                  final hasSynthOrFilterParams =
                                      _devicesHaveSynthOrFilterParams(
                                        devices,
                                        selectedTrackStr,
                                      );
                                  final hasDedicatedSpatialFx = devices
                                      .skip(1)
                                      .any(
                                        (DeviceEntry d) =>
                                            _isSpatialMixEffectDevice(
                                              d.deviceType,
                                            ),
                                      );
                                  final firstSpatialFxIndex = devices
                                      .indexWhere(
                                        (DeviceEntry d) =>
                                            d.slotIndex > 0 &&
                                            _isSpatialMixEffectDevice(
                                              d.deviceType,
                                            ),
                                      );
                                  return ListView(
                                    padding: const EdgeInsets.fromLTRB(
                                      12,
                                      10,
                                      12,
                                      24,
                                    ),
                                    children: <Widget>[
                                      if (devices.isEmpty)
                                        _buildEmptyDeviceState()
                                      else ...<Widget>[
                                        for (
                                          int i = 0;
                                          i < devices.length;
                                          i++
                                        ) ...<Widget>[
                                          if (i > 0) const SizedBox(height: 8),
                                          _buildDynamicDeviceCard(
                                            devices[i],
                                            trackId,
                                            i,
                                            selectedTrackStr,
                                            renderInlineSynthControls:
                                                hasSynthOrFilterParams &&
                                                i == 0 &&
                                                (_isSynthGeneratorDevice(
                                                      devices[i].deviceType,
                                                    ) ||
                                                    devices[i]
                                                        .params
                                                        .isNotEmpty),
                                            includeReverbOnSynth:
                                                !hasDedicatedSpatialFx,
                                            renderReverbKnobOnFx:
                                                hasSynthOrFilterParams &&
                                                i == firstSpatialFxIndex,
                                          ),
                                        ],
                                        if (!hasSynthOrFilterParams) ...<
                                          Widget
                                        >[
                                          const SizedBox(height: 10),
                                          _buildHardwareSynthRackCard(
                                            trackId,
                                            selectedTrackStr,
                                          ),
                                        ],
                                      ],
                                    ],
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
      ),
    );
  }
}

class _MobileBpmEditDialog extends StatefulWidget {
  const _MobileBpmEditDialog({
    required this.controller,
    required this.studioTheme,
  });

  final TonaStudioController controller;
  final StudioThemeData studioTheme;

  @override
  State<_MobileBpmEditDialog> createState() => _MobileBpmEditDialogState();
}

class _MobileBpmEditDialogState extends State<_MobileBpmEditDialog> {
  late final TextEditingController _textCtrl = TextEditingController(
    text: widget.controller.transport.bpm.round().toString(),
  );

  @override
  void dispose() {
    _textCtrl.dispose();
    super.dispose();
  }

  void _commitBpm() {
    final parsed = double.tryParse(_textCtrl.text.trim());
    if (parsed != null && parsed.isFinite) {
      widget.controller.setBpm(parsed.clamp(40.0, 240.0));
    }
    if (Navigator.of(context).canPop()) {
      Navigator.of(context).pop();
    }
  }

  @override
  Widget build(BuildContext context) {
    final st = widget.studioTheme;
    return Dialog(
      key: const Key('mobile_bpm_edit_dialog'),
      backgroundColor: st.surface,
      surfaceTintColor: Colors.transparent,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(10.0),
        side: BorderSide(color: st.divider, width: 0.8),
      ),
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 240.0),
        child: Padding(
          padding: const EdgeInsets.all(14.0),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              Text(
                'Set Tempo (BPM)',
                style: _monoBadgeTextStyle(
                  st.primaryText,
                  fontSize: 11.5,
                  fontWeight: FontWeight.w700,
                ),
              ),
              const SizedBox(height: 10.0),
              TextField(
                key: const Key('mobile_bpm_edit_field'),
                controller: _textCtrl,
                autofocus: true,
                keyboardType: const TextInputType.numberWithOptions(
                  decimal: true,
                ),
                style: _monoBadgeTextStyle(st.primaryText, fontSize: 12.0),
                decoration: InputDecoration(
                  isDense: true,
                  filled: true,
                  fillColor: st.card,
                  hintText: '40 – 240',
                  hintStyle: _monoBadgeTextStyle(st.mutedText),
                  contentPadding: const EdgeInsets.symmetric(
                    horizontal: 8.0,
                    vertical: 8.0,
                  ),
                  enabledBorder: OutlineInputBorder(
                    borderRadius: BorderRadius.circular(5.0),
                    borderSide: BorderSide.none,
                  ),
                  focusedBorder: OutlineInputBorder(
                    borderRadius: BorderRadius.circular(5.0),
                    borderSide: BorderSide(color: st.accentCyan, width: 0.8),
                  ),
                ),
                onSubmitted: (_) => _commitBpm(),
              ),
              const SizedBox(height: 12.0),
              Row(
                mainAxisAlignment: MainAxisAlignment.end,
                children: <Widget>[
                  InkWell(
                    key: const Key('mobile_bpm_edit_cancel_btn'),
                    onTap: () => Navigator.of(context).pop(),
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      height: 26.0,
                      padding: const EdgeInsets.symmetric(horizontal: 10.0),
                      decoration: BoxDecoration(
                        color: st.card,
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          'Cancel',
                          style: _monoBadgeTextStyle(st.secondaryText),
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(width: 6.0),
                  InkWell(
                    key: const Key('mobile_bpm_edit_apply_btn'),
                    onTap: _commitBpm,
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      height: 26.0,
                      padding: const EdgeInsets.symmetric(horizontal: 10.0),
                      decoration: BoxDecoration(
                        color: st.interactiveSurface,
                        borderRadius: BorderRadius.circular(5.0),
                      ),
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          'Apply',
                          style: _monoBadgeTextStyle(
                            st.primaryText,
                            fontWeight: FontWeight.w700,
                          ),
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
    );
  }
}
