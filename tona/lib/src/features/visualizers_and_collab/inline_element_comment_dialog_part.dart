part of 'inline_element_comment_popover.dart';

extension _InlineElementCommentDialogPartsExt
    on _InlineElementCommentDialogState {
  void _jumpToScriptLine(int lineNum) {
    final offset = resolveByteOffsetForScriptLine(
      widget.controller.activeFileSourceCode,
      lineNum,
    );
    widget.controller.setCodeDrawerVisible(true);
    widget.controller.updateCursorOffset(offset);
  }

  Widget _buildCommentDialogHeader(
    BuildContext context,
    int lineNum,
    List<ReviewCommentThread> threads,
    StudioThemeData studioTheme,
    bool isLightMode,
  ) {
    final isCompact = MediaQuery.sizeOf(context).width < 480.0;
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final activeFile =
        (widget.controller.activeTrackFile.isNotEmpty &&
                widget.controller.activeTrackFile != 'main.tona')
            ? widget.controller.activeTrackFile
            : (threads.isNotEmpty &&
                    (threads.first.filePath?.isNotEmpty ?? false)
                ? threads.first.filePath!
                : (widget.controller.activeTrackFile.isNotEmpty
                    ? widget.controller.activeTrackFile
                    : 'main.tona'));
    return Row(
      children: <Widget>[
        Expanded(
          child: Align(
            alignment: Alignment.centerLeft,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              onDoubleTap: _clearAllCommentInputs,
              child: Container(
                key: const Key('inline_comment_target_title_badge'),
                height: 24.0,
                padding: const EdgeInsets.symmetric(horizontal: 7.0),
                decoration: _kTransparentBadgeDeco,
                child: Center(
                  widthFactor: 1.0,
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      TonaSvgIcon(
                        TonaIcon.chatBubble,
                        size: 13.0,
                        color: studioTheme.secondaryText,
                      ),
                      const SizedBox(width: 5.0),
                      Flexible(
                        child: Text(
                          '${formatCommentElementKindLabel(widget.elementKind)} · ${widget.elementId}',
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: _monoText(
                            10.5,
                            studioTheme.primaryText,
                            FontWeight.w700,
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
        const SizedBox(width: 6.0),
        if (!isCompact) ...<Widget>[
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: () => _jumpToScriptLine(lineNum),
            child: Container(
              key: const Key('inline_comment_line_badge'),
              height: 24.0,
              padding: const EdgeInsets.symmetric(horizontal: 7.0),
              decoration: _kTransparentBadgeDeco,
              child: Center(
                widthFactor: 1.0,
                child: Text(
                  '$activeFile : Ln $lineNum',
                  style: _monoText(10.0, activeCyan, FontWeight.w700),
                ),
              ),
            ),
          ),
          const SizedBox(width: 6.0),
        ],
        GestureDetector(
          behavior: HitTestBehavior.opaque,
          onDoubleTap: () => _jumpToScriptLine(1),
          child: TextButton(
            key: Key(
              'inline_comment_jump_line_btn_${widget.elementKind}_${widget.elementId}',
            ),
            style: TextButton.styleFrom(
              backgroundColor: studioTheme.interactiveSurface,
              foregroundColor: studioTheme.secondaryText,
              minimumSize: const Size(0, 24.0),
              fixedSize: const Size.fromHeight(24.0),
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
              visualDensity: VisualDensity.compact,
              padding: const EdgeInsets.symmetric(horizontal: 8.0),
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(5.0),
                side: BorderSide.none,
              ),
            ),
            onPressed: () {
              _jumpToScriptLine(lineNum);
              if (Navigator.of(context).canPop()) {
                Navigator.of(context).pop();
              }
            },
            child: Text(
              'Jump to Ln $lineNum',
              style: _monoText(
                10.0,
                studioTheme.secondaryText,
                FontWeight.w600,
              ),
            ),
          ),
        ),
        const SizedBox(width: 6.0),
        InkWell(
          key: const Key('inline_comment_close_button'),
          borderRadius: BorderRadius.circular(5.0),
          onTap: () => Navigator.maybeOf(context)?.maybePop(),
          child: Container(
            width: 28.0,
            height: 28.0,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color: studioTheme.interactiveSurface,
              borderRadius: BorderRadius.circular(5.0),
            ),
            child: TonaSvgIcon(
              TonaIcon.close,
              size: 13.0,
              color: studioTheme.secondaryText,
            ),
          ),
        ),
      ],
    );
  }

  InputDecoration _buildCommentInputDeco(
    String hint,
    StudioThemeData studioTheme,
  ) {
    const borderless = OutlineInputBorder(
      borderRadius: BorderRadius.all(Radius.circular(5.0)),
      borderSide: BorderSide.none,
    );
    return InputDecoration(
      hintText: hint,
      hintStyle: TextStyle(
        fontSize: 11.0,
        color: studioTheme.mutedText,
        fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
      ),
      isDense: true,
      filled: true,
      fillColor: studioTheme.card,
      contentPadding: const EdgeInsets.symmetric(
        horizontal: 8.0,
        vertical: 6.0,
      ),
      border: borderless,
      enabledBorder: borderless,
      focusedBorder: borderless,
    );
  }

  Widget _buildCommentThreadCard(
    BuildContext context,
    ReviewCommentThread thread,
    int? resolvedLine,
    StudioThemeData studioTheme,
    bool isLightMode,
  ) {
    final replyCtrl = _replyCtrlFor(thread.id);
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final btnFg = isLightMode ? Colors.white : Colors.black;
    return Container(
      key: Key('inline_comment_thread_card_${thread.id}'),
      padding: const EdgeInsets.all(8.0),
      decoration: _kTransparentBadgeDeco,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          for (int mIdx = 0; mIdx < thread.messages.length; mIdx++)
            Padding(
              padding: const EdgeInsets.only(bottom: 4.0),
              child: Wrap(
                spacing: 5.0,
                runSpacing: 3.0,
                crossAxisAlignment: WrapCrossAlignment.center,
                children: <Widget>[
                  GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap:
                        () => _prependMentionToReply(
                          replyCtrl,
                          thread.messages[mIdx].authorName,
                        ),
                    child: Container(
                      key: Key(
                        'inline_comment_author_badge_${thread.id}_$mIdx',
                      ),
                      height: 18.0,
                      padding: const EdgeInsets.symmetric(horizontal: 5.0),
                      decoration: _kTransparentBadgeDeco,
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          '${thread.messages[mIdx].authorName}:',
                          style: _monoText(
                            10.0,
                            studioTheme.secondaryText,
                            FontWeight.w700,
                          ),
                        ),
                      ),
                    ),
                  ),
                  GestureDetector(
                    behavior: HitTestBehavior.opaque,
                    onDoubleTap:
                        thread.resolved
                            ? null
                            : () {
                              widget.controller.resolveElementComment(
                                thread.id,
                              );
                              _refreshCommentDialogState();
                            },
                    child: Container(
                      key: Key('inline_comment_msg_badge_${thread.id}_$mIdx'),
                      height: 18.0,
                      padding: const EdgeInsets.symmetric(horizontal: 6.0),
                      decoration: _kTransparentBadgeDeco,
                      child: Center(
                        widthFactor: 1.0,
                        child: Text(
                          thread.messages[mIdx].contentMarkdown,
                          style: _monoText(10.5, studioTheme.primaryText),
                        ),
                      ),
                    ),
                  ),
                ],
              ),
            ),
          const SizedBox(height: 4.0),
          Row(
            children: <Widget>[
              Expanded(
                child: StudioTextInputRegion(
                  child: SizedBox(
                    height: 28.0,
                    child: TextField(
                      key: Key('inline_comment_reply_input_${thread.id}'),
                      controller: replyCtrl,
                      selectionControls: EmptyTextSelectionControls(),
                      onSubmitted: (String val) {
                        final text = val.trim();
                        if (text.isEmpty) return;
                        widget.controller.replyToReviewComment(thread.id, text);
                        replyCtrl.clear();
                      },
                      style: TextStyle(
                        fontSize: 11.0,
                        color: studioTheme.primaryText,
                        fontFeatures: const <FontFeature>[
                          FontFeature.tabularFigures(),
                        ],
                      ),
                      decoration: _buildCommentInputDeco(
                        'Reply to thread...',
                        studioTheme,
                      ),
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 6.0),
              TextButton(
                key: Key('inline_comment_reply_btn_${thread.id}'),
                style: TextButton.styleFrom(
                  backgroundColor: activeCyan,
                  foregroundColor: btnFg,
                  minimumSize: const Size(0, 28.0),
                  fixedSize: const Size.fromHeight(28.0),
                  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  visualDensity: VisualDensity.compact,
                  padding: const EdgeInsets.symmetric(horizontal: 10.0),
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(5.0),
                    side: BorderSide.none,
                  ),
                ),
                onPressed: () {
                  final text = replyCtrl.text.trim();
                  if (text.isEmpty) return;
                  widget.controller.replyToReviewComment(thread.id, text);
                  replyCtrl.clear();
                },
                child: Text(
                  'Reply',
                  style: _monoText(10.5, btnFg, FontWeight.w700),
                ),
              ),
              const SizedBox(width: 6.0),
              TextButton(
                key: Key('inline_comment_resolve_btn_${thread.id}'),
                style: TextButton.styleFrom(
                  backgroundColor: studioTheme.interactiveSurface,
                  foregroundColor: studioTheme.secondaryText,
                  minimumSize: const Size(0, 28.0),
                  fixedSize: const Size.fromHeight(28.0),
                  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  visualDensity: VisualDensity.compact,
                  padding: const EdgeInsets.symmetric(horizontal: 10.0),
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(5.0),
                    side: BorderSide.none,
                  ),
                ),
                onPressed: () {
                  final activeCount =
                      widget.controller
                          .commentsForElement(
                            elementKind: widget.elementKind,
                            elementId: widget.elementId,
                            line: resolvedLine,
                            trackId: widget.trackId,
                            deviceId: widget.deviceId,
                            barBeat: widget.barBeat,
                          )
                          .where((ReviewCommentThread t) => !t.isResolved)
                          .length;
                  widget.controller.resolveReviewComment(thread.id);
                  if (activeCount <= 1 && Navigator.of(context).canPop()) {
                    Navigator.of(context).pop();
                  }
                },
                child: Text(
                  'Resolve',
                  style: _monoText(
                    10.5,
                    studioTheme.secondaryText,
                    FontWeight.w700,
                  ),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _buildNewInlineCommentRow(
    int? resolvedLine,
    StudioThemeData studioTheme,
    bool isLightMode,
  ) {
    final activeCyan =
        isLightMode ? const Color(0xFF0369A1) : AppConstants.accentCyan;
    final btnFg = isLightMode ? Colors.white : Colors.black;
    return Actions(
      actions: <Type, Action<Intent>>{
        DismissIntent: CallbackAction<DismissIntent>(
          onInvoke: (_) {
            Navigator.maybeOf(context)?.maybePop();
            return null;
          },
        ),
      },
      child: Row(
        children: <Widget>[
          Expanded(
            child: StudioTextInputRegion(
              child: SizedBox(
                height: 28.0,
                child: TextField(
                  key: Key(
                    'inline_comment_new_input_${widget.elementKind}_${widget.elementId}',
                  ),
                  controller: _newCommentCtrl,
                  focusNode: _newCommentFocusNode,
                  selectionControls: EmptyTextSelectionControls(),
                  autofocus: true,
                  onSubmitted: (_) => _submitNewComment(resolvedLine),
                  style: TextStyle(
                    fontSize: 11.5,
                    color: studioTheme.primaryText,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                  ),
                  decoration: _buildCommentInputDeco(
                    'Write a comment mapped to .tona line...',
                    studioTheme,
                  ),
                ),
              ),
            ),
          ),
          const SizedBox(width: 8.0),
          GestureDetector(
            behavior: HitTestBehavior.opaque,
            onDoubleTap: _clearNewCommentInput,
            child: KeyedSubtree(
              key: const Key('inline_comment_add_button'),
              child: ElevatedButton(
                key: Key(
                  'inline_comment_post_btn_${widget.elementKind}_${widget.elementId}',
                ),
                onPressed: () => _submitNewComment(resolvedLine),
                style: ElevatedButton.styleFrom(
                  backgroundColor: activeCyan,
                  foregroundColor: btnFg,
                  minimumSize: const Size(0, 28.0),
                  fixedSize: const Size.fromHeight(28.0),
                  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  visualDensity: VisualDensity.compact,
                  padding: const EdgeInsets.symmetric(horizontal: 12.0),
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(5.0),
                    side: BorderSide.none,
                  ),
                ),
                child: Text(
                  'Post Comment',
                  style: TextStyle(
                    fontSize: 11.0,
                    height: 1.0,
                    fontWeight: FontWeight.w700,
                    fontFeatures: const <FontFeature>[
                      FontFeature.tabularFigures(),
                    ],
                    color: btnFg,
                  ),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}
