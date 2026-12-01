part of 'visualizers_collab_and_agent_panel.dart';

extension _CollabSessionDialogRevisionsExt on _CollabSessionDialogState {
  List<Widget> _buildCollabSnapshotsAndRevisionsSections({
    required BuildContext context,
    required TonaStudioController c,
    required StudioThemeData theme,
    required Color cyanAccent,
    required Color amberAccent,
    required Color tealAccent,
    required bool isShort,
  }) {
    return <Widget>[
      if (c.jjSnapshots.any((s) => s.isKeyframe)) ...<Widget>[
        SizedBox(height: isShort ? 5.0 : 10.0),
        Align(
          alignment: Alignment.centerLeft,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: () => _resetDialogInputs(c),
            child: Container(
              key: const Key('collab_dialog_snapshots_header_badge'),
              height: 18.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              decoration: _CollabSessionDialogState._innerBadgeDeco,
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  'Snapshots',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w600,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: theme.secondaryText,
                  ),
                ),
              ),
            ),
          ),
        ),
        SizedBox(height: isShort ? 3.0 : 6.0),
        ConstrainedBox(
          constraints: BoxConstraints(maxHeight: isShort ? 26.0 : 110.0),
          child: Builder(
            builder: (BuildContext context) {
              final keyframeSnaps = c.jjSnapshots
                  .where((s) => s.isKeyframe)
                  .toList(growable: false);
              return ListView.separated(
                shrinkWrap: true,
                itemCount: keyframeSnaps.length,
                separatorBuilder:
                    (_, _) => Divider(
                      height: 6.0,
                      thickness: 0.8,
                      color: theme.divider,
                    ),
                itemBuilder: (BuildContext context, int idx) {
                  final snap = keyframeSnaps[keyframeSnaps.length - 1 - idx];
                  void checkoutSnap() {
                    c.checkoutJjRevision(snap.changeId);
                    _clearCopiedLinkFlag();
                  }

                  return Row(
                    children: <Widget>[
                      GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: checkoutSnap,
                        child: Container(
                          key: Key('collab_snapshot_id_badge_${snap.changeId}'),
                          height: 24.0,
                          padding: const EdgeInsets.symmetric(horizontal: 7.0),
                          decoration: _CollabSessionDialogState._innerBadgeDeco,
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              snap.changeId,
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.5,
                                height: 1.0,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: amberAccent,
                              ),
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 8.0),
                      Expanded(
                        child: Align(
                          alignment: Alignment.centerLeft,
                          child: GestureDetector(
                            behavior: HitTestBehavior.opaque,
                            onDoubleTap: checkoutSnap,
                            child: Container(
                              key: Key(
                                'collab_snapshot_label_badge_${snap.changeId}',
                              ),
                              height: 24.0,
                              padding: const EdgeInsets.symmetric(
                                horizontal: 7.0,
                              ),
                              decoration:
                                  _CollabSessionDialogState._innerBadgeDeco,
                              child: Center(
                                widthFactor: 1.0,
                                child: Row(
                                  mainAxisSize: MainAxisSize.min,
                                  children: <Widget>[
                                    Flexible(
                                      child: Text(
                                        MediaQuery.sizeOf(context).width < 460.0
                                            ? snap.label.replaceFirst(
                                              'branch/fork: ',
                                              'fork: ',
                                            )
                                            : snap.label,
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: TextStyle(
                                          fontFamily:
                                              AppConstants.monoFontFamily,
                                          fontSize: 10.5,
                                          height: 1.0,
                                          fontFeatures: const <FontFeature>[
                                            FontFeature.tabularFigures(),
                                          ],
                                          color: theme.primaryText,
                                        ),
                                      ),
                                    ),
                                  ],
                                ),
                              ),
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(width: 8.0),
                      InkWell(
                        key: Key('collab_checkout_jj_${snap.changeId}'),
                        onTap: checkoutSnap,
                        borderRadius: BorderRadius.circular(5.0),
                        child: Container(
                          key: Key('collab_checkout_jj_badge_${snap.changeId}'),
                          height: 24.0,
                          padding: const EdgeInsets.symmetric(horizontal: 8.0),
                          decoration: BoxDecoration(
                            color: theme.card,
                            borderRadius: BorderRadius.circular(5.0),
                            border: Border.all(
                              color: theme.divider,
                              width: 0.8,
                            ),
                          ),
                          child: Center(
                            widthFactor: 1.0,
                            child: Text(
                              'Restore',
                              style: TextStyle(
                                fontFamily: AppConstants.monoFontFamily,
                                fontSize: 10.5,
                                height: 1.0,
                                fontWeight: FontWeight.w600,
                                fontFeatures: const <FontFeature>[
                                  FontFeature.tabularFigures(),
                                ],
                                color: theme.secondaryText,
                              ),
                            ),
                          ),
                        ),
                      ),
                    ],
                  );
                },
              );
            },
          ),
        ),
      ],
      if (c.revisionHistory.isNotEmpty) ...<Widget>[
        SizedBox(height: isShort ? 5.0 : 10.0),
        Align(
          alignment: Alignment.centerLeft,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: () => _resetDialogInputs(c),
            child: Container(
              key: const Key('collab_dialog_revisions_header_badge'),
              height: 18.0,
              padding: const EdgeInsets.symmetric(horizontal: 6.0),
              decoration: _CollabSessionDialogState._innerBadgeDeco,
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  'Version History',
                  style: TextStyle(
                    fontFamily: AppConstants.monoFontFamily,
                    fontSize: 10.0,
                    height: 1.0,
                    fontWeight: FontWeight.w600,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: theme.secondaryText,
                  ),
                ),
              ),
            ),
          ),
        ),
        SizedBox(height: isShort ? 3.0 : 6.0),
        ConstrainedBox(
          constraints: BoxConstraints(maxHeight: isShort ? 26.0 : 124.0),
          child: ListView.separated(
            padding: const EdgeInsets.only(bottom: 8.0),
            shrinkWrap: true,
            itemCount: c.revisionHistory.length,
            separatorBuilder:
                (_, _) =>
                    Divider(height: 8.0, thickness: 0.8, color: theme.divider),
            itemBuilder: (BuildContext context, int idx) {
              final rev = c.revisionHistory[c.revisionHistory.length - 1 - idx];
              final isNarrowRev = MediaQuery.sizeOf(context).width < 460.0;
              final shaLen = isNarrowRev ? 6 : 8;
              final shaShort =
                  rev.sha256Hex.length >= shaLen
                      ? rev.sha256Hex.substring(0, shaLen)
                      : rev.sha256Hex;
              final revLabel =
                  isNarrowRev
                      ? 'r${rev.revision} · $shaShort'
                      : 'rev ${rev.revision} · $shaShort';
              final descLabel =
                  (isNarrowRev &&
                          rev.authorPeerId.toLowerCase().startsWith('local'))
                      ? rev.description
                      : '${rev.description} (${rev.authorPeerId})';
              void restoreRev() {
                c.restoreRevision(rev.revision);
                if (rev.sourceSnapshot.isNotEmpty &&
                    c.sourceCode != rev.sourceSnapshot) {
                  c.loadScript(rev.sourceSnapshot, quantized: true);
                }
                _clearCopiedLinkFlag();
              }

              return Row(
                children: <Widget>[
                  GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap: restoreRev,
                    child: Container(
                      key: Key('collab_rev_id_badge_${rev.revision}'),
                      height: 24.0,
                      padding: EdgeInsets.symmetric(
                        horizontal: isNarrowRev ? 4.5 : 7.0,
                      ),
                      decoration: _CollabSessionDialogState._innerBadgeDeco,
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          revLabel,
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.5,
                            height: 1.0,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: cyanAccent,
                          ),
                        ),
                      ),
                    ),
                  ),
                  SizedBox(width: isNarrowRev ? 4.0 : 8.0),
                  Expanded(
                    child: Align(
                      alignment: Alignment.centerLeft,
                      child: GestureDetector(
                        behavior: HitTestBehavior.opaque,
                        onDoubleTap: restoreRev,
                        child: Container(
                          key: Key('collab_rev_desc_badge_${rev.revision}'),
                          height: 24.0,
                          padding: EdgeInsets.symmetric(
                            horizontal: isNarrowRev ? 4.0 : 7.0,
                          ),
                          decoration: _CollabSessionDialogState._innerBadgeDeco,
                          child: Center(
                            widthFactor: 1.0,
                            child: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: <Widget>[
                                Flexible(
                                  child: Text(
                                    descLabel,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: TextStyle(
                                      fontFamily: AppConstants.monoFontFamily,
                                      fontSize: 10.5,
                                      height: 1.0,
                                      fontFeatures: const <FontFeature>[
                                        FontFeature.tabularFigures(),
                                      ],
                                      color: theme.primaryText,
                                    ),
                                  ),
                                ),
                              ],
                            ),
                          ),
                        ),
                      ),
                    ),
                  ),
                  SizedBox(width: isNarrowRev ? 4.0 : 8.0),
                  TonaZeroLatencyTap.ink(
                    gestureKey: Key('collab_restore_rev_${rev.revision}'),
                    onTap: restoreRev,
                    onDoubleTap: () {
                      final latest = c.revisionHistory.last;
                      c.restoreRevision(latest.revision);
                      if (latest.sourceSnapshot.isNotEmpty &&
                          c.sourceCode != latest.sourceSnapshot) {
                        c.loadScript(latest.sourceSnapshot, quantized: true);
                      }
                      _clearCopiedLinkFlag();
                    },
                    borderRadius: BorderRadius.circular(5.0),
                    child: Container(
                      key: Key('collab_restore_rev_badge_${rev.revision}'),
                      height: 24.0,
                      padding: const EdgeInsets.symmetric(horizontal: 8.0),
                      decoration: BoxDecoration(
                        color: theme.card,
                        borderRadius: BorderRadius.circular(5.0),
                        border: Border.all(
                          color: tealAccent.withValues(alpha: 0.65),
                          width: 0.8,
                        ),
                      ),
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          'Restore',
                          style: TextStyle(
                            fontFamily: AppConstants.monoFontFamily,
                            fontSize: 10.5,
                            height: 1.0,
                            fontWeight: FontWeight.w600,
                            fontFeatures: const <FontFeature>[
                              FontFeature.tabularFigures(),
                            ],
                            color: tealAccent,
                          ),
                        ),
                      ),
                    ),
                  ),
                ],
              );
            },
          ),
        ),
      ],
    ];
  }
}
