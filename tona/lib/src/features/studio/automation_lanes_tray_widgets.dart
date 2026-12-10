import 'package:flutter/material.dart';
import 'package:tona/src/core/widgets/tona_zero_latency_tap.dart';

import '../../core/constants/app_constants.dart';
import '../../core/icons/tona_icons.dart';
import '../../core/models/studio_models.dart';
import '../../core/widgets/editor_zoom_surface.dart';
import '../preferences/theme_manager.dart';

TextStyle _trayHelperMonoStyle(
  Color color, {
  double fontSize = 10.0,
  FontWeight fontWeight = FontWeight.w500,
}) => TextStyle(
  fontFamily: AppConstants.monoFontFamily,
  fontSize: fontSize,
  height: 1.0,
  fontWeight: fontWeight,
  fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
  color: color,
);

BoxDecoration _trayHelperClearDeco() => BoxDecoration(
  color: Colors.transparent,
  borderRadius: BorderRadius.circular(5.0),
  border: Border.all(color: Colors.transparent, width: 0.8),
);

bool _isTrayHelperLight(StudioThemeData t) =>
    t.mode == StudioThemeMode.abletonLight ||
    t.background.computeLuminance() > 0.45;

/// Stateless Audio detail tab toolbar extracted from `BottomDetailTrayAutomationPart`.
class BottomDetailAudioToolbarBar extends StatelessWidget {
  const BottomDetailAudioToolbarBar({
    super.key,
    required this.theme,
    required this.subModeSelector,
    required this.zoomFactor,
    required this.showTransients,
    required this.zoomInKey,
    required this.zoomOutKey,
    required this.zoomResetKey,
    required this.transientToggleKey,
    required this.onSetZoom,
    required this.onToggleTransients,
  });

  final StudioThemeData theme;
  final Widget subModeSelector;
  final double zoomFactor;
  final bool showTransients;
  final Key zoomInKey;
  final Key zoomOutKey;
  final Key zoomResetKey;
  final Key transientToggleKey;
  final ValueChanged<double> onSetZoom;
  final VoidCallback onToggleTransients;

  Widget _buildZoomBtn(
    Key key,
    TonaIcon icon,
    Color color,
    String tooltip,
    VoidCallback onTap,
  ) => Padding(
    padding: const EdgeInsets.only(right: 4.0),
    child: Tooltip(
      message: tooltip,
      child: InkWell(
        key: key,
        onTap: onTap,
        borderRadius: BorderRadius.circular(5.0),
        child: Container(
          width: 20.0,
          height: 20.0,
          alignment: Alignment.center,
          decoration: BoxDecoration(
            color: theme.interactiveSurface,
            borderRadius: BorderRadius.circular(5.0),
          ),
          child: TonaSvgIcon(icon, size: 13.0, color: color),
        ),
      ),
    ),
  );

  @override
  Widget build(BuildContext context) {
    return Container(
      height: 26.0,
      padding: const EdgeInsets.symmetric(horizontal: 8.0),
      color: theme.surface,
      alignment: Alignment.centerLeft,
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: <Widget>[
            subModeSelector,
            const SizedBox(width: 6.0),
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: () {
                onSetZoom(1.0);
                if (!showTransients) onToggleTransients();
              },
              child: Container(
                key: const Key('audio_toolbar_zoom_badge'),
                height: 20.0,
                constraints: const BoxConstraints(minWidth: 64.0),
                padding: const EdgeInsets.symmetric(horizontal: 6.0),
                decoration: _trayHelperClearDeco(),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    'Zoom: ${(zoomFactor * 100).round()}%',
                    style: _trayHelperMonoStyle(theme.secondaryText),
                  ),
                ),
              ),
            ),
            const SizedBox(width: 8.0),
            _buildZoomBtn(
              zoomInKey,
              TonaIcon.zoomIn,
              theme.secondaryText,
              'Zoom In (Ctrl+Scroll)',
              () => onSetZoom(zoomFactor * kEditorWheelZoomBase),
            ),
            _buildZoomBtn(
              zoomOutKey,
              TonaIcon.zoomOut,
              theme.secondaryText,
              'Zoom Out (Ctrl+Scroll)',
              () => onSetZoom(zoomFactor / kEditorWheelZoomBase),
            ),
            _buildZoomBtn(
              zoomResetKey,
              TonaIcon.refresh,
              theme.mutedText,
              'Reset Zoom',
              () => onSetZoom(1.0),
            ),
            const SizedBox(width: 8.0),
            TonaZeroLatencyTap.ink(
              gestureKey: transientToggleKey,
              onTap: onToggleTransients,
              onDoubleTap: () {
                if (!showTransients) onToggleTransients();
              },
              borderRadius: BorderRadius.circular(5.0),
              child: Container(
                height: 20.0,
                constraints: const BoxConstraints(minWidth: 96.0),
                padding: const EdgeInsets.symmetric(horizontal: 7.0),
                decoration: BoxDecoration(
                  color:
                      showTransients
                          ? theme.interactiveSurface
                          : Colors.transparent,
                  borderRadius: BorderRadius.circular(5.0),
                ),
                child: Center(
                  widthFactor: 1.0,
                  child: Text(
                    'Transients: ${showTransients ? "ON" : "OFF"}',
                    style: _trayHelperMonoStyle(
                      showTransients ? theme.primaryText : theme.mutedText,
                    ),
                  ),
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Stateless Automation detail tab toolbar extracted from `BottomDetailTrayAutomationPart`.
class BottomDetailAutomationToolbarBar extends StatelessWidget {
  const BottomDetailAutomationToolbarBar({
    super.key,
    required this.theme,
    required this.lanes,
    required this.activeLaneIndex,
    required this.laneSelectorKey,
    required this.addPointBtnKey,
    required this.deletePointBtnKey,
    required this.onResetLaneZero,
    required this.onLaneChanged,
    required this.onAddPoint,
    required this.onDeletePoint,
    this.zoomFactor = 1.0,
    this.zoomInKey,
    this.zoomOutKey,
    this.zoomResetKey,
    this.onSetZoom,
  });

  final StudioThemeData theme;
  final List<String> lanes;
  final int activeLaneIndex;
  final Key laneSelectorKey;
  final Key addPointBtnKey;
  final Key deletePointBtnKey;
  final VoidCallback onResetLaneZero;
  final ValueChanged<int> onLaneChanged;
  final VoidCallback onAddPoint;
  final VoidCallback onDeletePoint;
  final double zoomFactor;
  final Key? zoomInKey;
  final Key? zoomOutKey;
  final Key? zoomResetKey;
  final ValueChanged<double>? onSetZoom;

  Widget _buildZoomIconBtn(
    Key? key,
    TonaIcon icon,
    String tooltip,
    VoidCallback onTap,
  ) => Tooltip(
    message: tooltip,
    child: InkWell(
      key: key,
      onTap: onTap,
      borderRadius: BorderRadius.circular(5.0),
      child: SizedBox(
        width: 22.0,
        height: 22.0,
        child: Center(
          child: TonaSvgIcon(icon, size: 13.0, color: theme.secondaryText),
        ),
      ),
    ),
  );

  Widget _buildPill(Key key, String label, VoidCallback onTap) => InkWell(
    key: key,
    onTap: onTap,
    borderRadius: BorderRadius.circular(5.0),
    child: Container(
      height: 22.0,
      padding: const EdgeInsets.symmetric(horizontal: 8.0),
      decoration: BoxDecoration(
        color: theme.interactiveSurface,
        borderRadius: BorderRadius.circular(5.0),
      ),
      child: Center(
        widthFactor: 1.0,
        child: Text(
          label,
          style: _trayHelperMonoStyle(
            theme.secondaryText,
            fontWeight: FontWeight.w600,
          ),
        ),
      ),
    ),
  );

  @override
  Widget build(BuildContext context) {
    final activeCyan =
        _isTrayHelperLight(theme)
            ? const Color(0xFF0369A1)
            : AppConstants.accentCyan;
    return Container(
      height: 28.0,
      padding: const EdgeInsets.symmetric(horizontal: 8.0),
      color: theme.surface,
      child: Row(
        children: <Widget>[
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: onResetLaneZero,
            child: Container(
              key: const Key('automation_toolbar_lane_label_badge'),
              height: 22.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              decoration: _trayHelperClearDeco(),
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  'Lane:',
                  style: _trayHelperMonoStyle(theme.secondaryText),
                ),
              ),
            ),
          ),
          const SizedBox(width: 6.0),
          Container(
            key: const Key('automation_lane_selector_box'),
            height: 22.0,
            padding: const EdgeInsets.symmetric(horizontal: 7.0),
            decoration: BoxDecoration(
              color: theme.card,
              borderRadius: BorderRadius.circular(5.0),
              border: Border.all(color: theme.divider, width: 0.8),
            ),
            child: Center(
              widthFactor: 1.0,
              child: DropdownButtonHideUnderline(
                child: DropdownButton<int>(
                  key: laneSelectorKey,
                  value: activeLaneIndex.clamp(0, lanes.length - 1),
                  dropdownColor: theme.card,
                  isDense: true,
                  iconSize: 14.0,
                  style: _trayHelperMonoStyle(activeCyan),
                  items: List<DropdownMenuItem<int>>.generate(
                    lanes.length,
                    (int index) => DropdownMenuItem<int>(
                      value: index,
                      child: Container(
                        key: Key('automation_lane_dropdown_item_badge_$index'),
                        height: 16.0,
                        padding: const EdgeInsets.symmetric(horizontal: 5.0),
                        decoration: _trayHelperClearDeco(),
                        child: Center(
                          widthFactor: 1.0,
                          child: Text(
                            lanes[index],
                            style: _trayHelperMonoStyle(activeCyan),
                          ),
                        ),
                      ),
                    ),
                  ),
                  onChanged: (int? newLane) {
                    if (newLane != null) onLaneChanged(newLane);
                  },
                ),
              ),
            ),
          ),
          const Spacer(),
          if (onSetZoom case final ValueChanged<double> setZoom) ...<Widget>[
            _buildZoomIconBtn(
              zoomOutKey,
              TonaIcon.zoomOut,
              'Zoom Out (Ctrl+Scroll)',
              () => setZoom(zoomFactor / kEditorWheelZoomBase),
            ),
            _buildZoomIconBtn(
              zoomInKey,
              TonaIcon.zoomIn,
              'Zoom In (Ctrl+Scroll)',
              () => setZoom(zoomFactor * kEditorWheelZoomBase),
            ),
            _buildZoomIconBtn(
              zoomResetKey,
              TonaIcon.fitScreen,
              'Reset Zoom',
              () => setZoom(1.0),
            ),
            const SizedBox(width: 6.0),
          ],
          _buildPill(addPointBtnKey, '+ Point', onAddPoint),
          const SizedBox(width: 6.0),
          _buildPill(deletePointBtnKey, '- Delete', onDeletePoint),
        ],
      ),
    );
  }
}

/// Overflow menu item descriptor for `BottomDetailShellMoreMenu`.
typedef BottomDetailMoreMenuChoice =
    ({Key key, String value, TonaIcon icon, String label, bool selected});

/// Stateless shell overflow menu button extracted from `BottomDetailTrayAutomationPart`.
class BottomDetailShellMoreMenu extends StatelessWidget {
  const BottomDetailShellMoreMenu({
    super.key,
    required this.studioTheme,
    required this.activeOverflowLabel,
    required this.primaryChoices,
    required this.auxChoices,
    required this.onSelected,
    this.compact = false,
  });

  final StudioThemeData studioTheme;
  final String? activeOverflowLabel;
  final List<BottomDetailMoreMenuChoice> primaryChoices;
  final List<BottomDetailMoreMenuChoice> auxChoices;
  final ValueChanged<String> onSelected;
  final bool compact;

  Widget _buildRow(
    TonaIcon icon,
    String label,
    bool isSelected,
    Color activeCyan,
  ) => Row(
    mainAxisSize: MainAxisSize.min,
    children: <Widget>[
      TonaSvgIcon(
        icon,
        size: 12.0,
        color: isSelected ? activeCyan : studioTheme.secondaryText,
      ),
      const SizedBox(width: 8.0),
      Flexible(
        child: Text(
          label,
          overflow: TextOverflow.ellipsis,
          style: _trayHelperMonoStyle(
            isSelected ? activeCyan : studioTheme.primaryText,
            fontSize: 10.5,
            fontWeight: isSelected ? FontWeight.w700 : FontWeight.w500,
          ),
        ),
      ),
    ],
  );

  @override
  Widget build(BuildContext context) {
    final isLightMode = _isTrayHelperLight(studioTheme);
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : studioTheme.accentCyan;
    final isOverflowActive = activeOverflowLabel != null;
    return PopupMenuButton<String>(
      key: const Key('bottom_detail_more_menu'),
      tooltip: 'More Tools',
      padding: EdgeInsets.zero,
      color: studioTheme.card,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(5.0),
        side: BorderSide(color: studioTheme.divider, width: 0.8),
      ),
      onSelected: onSelected,
      itemBuilder:
          (BuildContext context) => <PopupMenuEntry<String>>[
            for (final c in primaryChoices)
              PopupMenuItem<String>(
                key: c.key,
                value: c.value,
                height: 32.0,
                child: _buildRow(c.icon, c.label, c.selected, activeCyan),
              ),
            const PopupMenuDivider(height: 8.0),
            for (final c in auxChoices)
              PopupMenuItem<String>(
                key: c.key,
                value: c.value,
                height: 32.0,
                child: _buildRow(c.icon, c.label, c.selected, activeCyan),
              ),
          ],
      child: Container(
        height: 22.0,
        margin: EdgeInsets.only(right: compact ? 1.5 : 4.0),
        padding: EdgeInsets.symmetric(horizontal: compact ? 4.5 : 7.0),
        decoration: BoxDecoration(
          color:
              isOverflowActive
                  ? activeCyan.withValues(alpha: isLightMode ? 0.16 : 0.22)
                  : Colors.transparent,
          borderRadius: BorderRadius.circular(5.0),
          border: Border.all(
            color: isOverflowActive ? activeCyan : Colors.transparent,
            width: 0.8,
          ),
        ),
        child: Center(
          widthFactor: 1.0,
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Text(
                activeOverflowLabel != null
                    ? 'More · $activeOverflowLabel'
                    : 'More',
                style: _trayHelperMonoStyle(
                  isOverflowActive ? activeCyan : studioTheme.secondaryText,
                  fontWeight:
                      isOverflowActive ? FontWeight.w700 : FontWeight.w500,
                ),
              ),
              const SizedBox(width: 2.0),
              TonaSvgIcon(
                TonaIcon.chevronDown,
                size: 10.0,
                color:
                    isOverflowActive ? activeCyan : studioTheme.secondaryText,
              ),
            ],
          ),
        ),
      ),
    );
  }
}
