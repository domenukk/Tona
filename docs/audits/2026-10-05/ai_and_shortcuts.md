# Tona Flutter Studio audit: keyboard shortcuts and the AI agent

Repo: `tona`. This was a read-only pass; no repo files were changed.
Paths below are relative to the repo root. `FS/` = `tona/lib/`, `VS/` = `crates/tonalang/src/`.

---

## A. Shortcuts fire while typing

### A.1 Where the shortcuts live

There is exactly **one** global keyboard handler. There are no `Shortcuts`/`Actions`/`CallbackShortcuts`/`HardwareKeyboard.addHandler`/`KeyboardListener` anywhere else. The only other `onKeyEvent` is local, in `sample_timeline_clip_view.dart:406`.

| Piece                                                                                                                                                                                                                                                                                                                                                                   | Evidence                                                                                                |
| ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------- |
| Root `Focus(autofocus: true, onKeyEvent: _handleGlobalKeyEvent)` wraps the whole studio, **inside** `MaterialApp.home`                                                                                                                                                                                                                                                  | `FS/src/features/studio/live_studio_app_shell.dart:273-276`                                             |
| Chord builder: turns the key event into a string (`'Space'`, `'Tab'`, `'A'`, `'Meta+KeyD'`, `'Alt+Digit3'`…). Treats Ctrl the same as Meta.                                                                                                                                                                                                                             | `live_studio_app_shell.dart:81-132`                                                                     |
| Dispatcher: `Alt+Digit1..5` zoom is handled with **no lookup at all** (`:143-154`). Everything else goes through `resolveShortcut(chord)` with **no text-focus flag** (`:156`), then returns `KeyEventResult.handled` (`:234`).                                                                                                                                         | `live_studio_app_shell.dart:134-235`                                                                    |
| Keymap: unmodified bindings `'Space'` (play), `'Shift+Space'`, `'Tab'`, `'Shift+Tab'`, `'A'`, `'V'`, `'B'`, `'C'`, `'S'`, `'W'`, `'R'`, plus `'Equals'` (Pro Tools profile), `F5/F7/F9`, and Ctrl/Meta+`D/E/J/L/M/U/1-4`                                                                                                                                                | `FS/src/core/input/keymap_controller.dart:92-137` (`'Space'` :96, `'Tab'` :101, `'A'` :109, `'R'` :119) |
| `resolveShortcut(chord, {bool isTextEditorFocused = false})` already has a yield flag, but **the shell never passes it**. Only a unit test uses it. Even when set, it only yields chords with `length == 1` (single letters), so `Space`, `Tab`, `Shift+Space`, `Equals` and the Ctrl/Meta editing chords would still fire.                                             | `keymap_controller.dart:78-90`; test-only use in `test/sample_and_adaptive_studio_test.dart:131-153`    |
| Text inputs affected: the code editor `TextField` (`FS/src/features/editor/tona_code_editor_panel.dart:318`), the AI prompt field (`visualizers_collab_and_agent_panel.dart:974`), collab/comment fields (`:447`, `:478`), the preferences fields, the library search (`live_arranger_fx_and_library_panel.dart`), and the sampler fields (`sampler_chop_widgets.dart`) | `rg "TextField\("`                                                                                      |

### A.2 Root cause (exact mechanism)

1. Flutter sends a key event to `FocusManager.primaryFocus` (the `EditableText`'s focus node) and then **bubbles it up through ancestor `Focus` nodes**. The studio's root `Focus` is one of those ancestors.
2. Typed characters don't come from `onKeyEvent`. They arrive later through the platform text-input/IME channel, and **only if no framework handler returned `handled`**. Desktop and web embedders drop an event's character when the framework says it handled it.
3. Flutter's text-field protections are registered in `WidgetsApp`/`MaterialApp`, which sits **above** `home`. Those protections are `DefaultTextEditingShortcuts` (e.g. `Space → DoNothingAndStopPropagationTextIntent`, which overrides `Space → ActivateIntent`) and the default `Shortcuts`. So in bubbling order the event reaches the studio's root `Focus` **before** those protections can stop it.
4. `_handleGlobalKeyEvent` returns `KeyEventResult.handled` for every bound chord. The result is that **the shortcut fires and the character is swallowed**: pressing `Space` in the editor toggles play and inserts no space, and `c`/`s`/`b`/`r`/`a`/`v`/`w` switch tools or reverse clips instead of typing. `Tab` switches Arrangement/Session. `Alt/⌥+digit` (which types characters like `¡™£` on macOS) always zooms, and `Ctrl+D/E/U/L/M/J` (forward-delete and Emacs-style editing keys) run studio actions.
5. Unbound letters (`d`, `x`, …) type normally because `resolveShortcut` returns null and the handler returns `ignored`. That's why the bug looks intermittent.

Secondary issues:

- **Focus never goes back to the studio.** On desktop and web a mouse tap outside a Material `TextField` doesn't unfocus it, so after editing, global shortcuts stay "dead" until the user clicks another focusable widget. Nothing calls `unfocus()` on Escape or on a timeline tap.
- Chords are plain strings (`'Alt+Meta+KeyC'`), which goes against the strong-typing rule. `StudioPreferences.keymapProfile` is also a string (`studio_preferences_models.dart:139`) instead of `KeymapProfilePreset`.

### A.3 Recommended fix

The goal is to make yielding to text input a typed, per-action policy that's checked at dispatch time, and to keep a single dispatch path.

**Step 1 – typed activators and per-action text policy** (`keymap_controller.dart`):

```dart
/// Whether a shortcut may fire while a text input has primary focus.
enum TextFocusPolicy {
  /// Plain keys / editing chords: always yield to the text field.
  yieldToTextInput,
  /// Multi-modifier chords that no text field uses (⌥⌘C, ⌥⌘P, F9…): fire everywhere.
  global,
}

enum StudioAction {
  togglePlayPause('transport.play_pause', 'Play / Pause', TextFocusPolicy.yieldToTextInput),
  toggleCodeDrawer('view.toggle_code_drawer', 'Toggle Code Drawer', TextFocusPolicy.global),
  // ...
  ;
  const StudioAction(this.actionId, this.label, this.textFocusPolicy);
  final String actionId;
  final String label;
  final TextFocusPolicy textFocusPolicy;
}

// Profiles become Map<SingleActivator, StudioAction>, not Map<String, StudioAction>.
const SingleActivator kPlayPause = SingleActivator(LogicalKeyboardKey.space);
const SingleActivator kToggleCode =
    SingleActivator(LogicalKeyboardKey.keyC, alt: true, meta: true); // + control: true variant for Linux/Win
```

Also delete the dead `isTextEditorFocused` / `length == 1` logic and the zoom presets handled outside the keymap. `Alt+Digit` zoom becomes a normal `StudioAction.zoomPreset1..5` entry with `yieldToTextInput`.

**Step 2 – Flutter-native dispatch with an `isEnabled` gate** (`live_studio_app_shell.dart`). Replace the root `Focus(onKeyEvent:)` with `Shortcuts` + `Actions`. If an `Action` reports `isEnabled == false`, `ShortcutManager` returns `ignored`, so the event goes on to `DefaultTextEditingShortcuts` and the IME and the character gets typed:

```dart
class StudioActionIntent extends Intent {
  const StudioActionIntent(this.action);
  final StudioAction action;
}

bool isTextInputFocused() {
  final ctx = FocusManager.instance.primaryFocus?.context;
  if (ctx == null) return false;
  return ctx.widget is EditableText ||
      ctx.findAncestorStateOfType<EditableTextState>() != null;
}

class StudioShortcutAction extends ContextAction<StudioActionIntent> {
  StudioShortcutAction(this.dispatcher);
  final StudioActionDispatcher dispatcher; // existing switch moved out of the State into its own class

  @override
  bool isEnabled(StudioActionIntent intent, [BuildContext? context]) =>
      intent.action.textFocusPolicy == TextFocusPolicy.global || !isTextInputFocused();

  @override
  Object? invoke(StudioActionIntent intent, [BuildContext? context]) {
    dispatcher.dispatch(intent.action);
    return null;
  }
}

// build():
Shortcuts(
  shortcuts: <ShortcutActivator, Intent>{
    for (final MapEntry(:key, :value) in controller.keymapController.bindings.entries)
      key: StudioActionIntent(value),
  },
  child: Actions(
    actions: <Type, Action<Intent>>{
      StudioActionIntent: StudioShortcutAction(dispatcher),
    },
    child: Focus(autofocus: true, child: /* WindowStageManager ... */),
  ),
)
```

**Step 3 – give focus back to the studio**:

- Wrap the text inputs in a shared `StudioTextField` (one place to own the behavior) with `onTapOutside: (_) => FocusManager.instance.primaryFocus?.unfocus()`, and map `Escape → unfocus` through a `Shortcuts` entry around it.
- Code editor: `Ctrl/⌘+Enter → Evaluate` (a `global` action), and `Tab` inserts indentation instead of changing view. Space-to-play while editing is then `Esc, Space` (Ableton behavior) or a dedicated global chord like `Ctrl/⌘+Space`. Document this in the keymap profile descriptions.

**Optional belt and braces:** the custom `StudioTextField` can also install `Shortcuts({SingleActivator(space): DoNothingAndStopPropagationTextIntent(), ...letters})` so it's protected even if someone later adds a raw `onKeyEvent` handler higher up.

### A.4 Test plan (`tona/test/keyboard_text_focus_yield_test.dart`)

Reuse the harness from `test/studio_screens_capture_test.dart:36-39,610`:

1. **Space in the code editor does not toggle transport.** Open the drawer (`studio_toggle_code_drawer_button`), tap `AppConstants.codeEditorTextFieldKey`, then `final handled = await tester.sendKeyEvent(LogicalKeyboardKey.space);`. Expect `handled == false`, `controller.isPlaying` unchanged, and after `tester.testTextInput.enterText('a b')`, `controller.sourceCode` contains `'a b'`.
2. **Tool letters yield.** For `c, s, b, v, w, r, a`, focus the editor and expect `sendKeyEvent` returns `false`, plus `controller.activeEditTool == 'pointer'`, automation lanes unchanged, and sample clip not reversed.
3. **Tab, Shift+Tab, Alt+Digit1, Ctrl+D, Ctrl+E in the editor**: not handled, and arrangement/session mode, zoom, and section count unchanged.
4. **Global chords still work while typing.** `⌥⌘C` / `Ctrl+Alt+C` toggles the code drawer even while the editor has focus.
5. **Shortcuts come back after unfocus.** Press Escape (or tap the timeline), then Space returns `handled == true` and toggles `isPlaying`.
6. **Run cases 1-3 against every text input**: `coProducerPromptFieldKey`, collab comment field, library search, preferences fields, sampler name field.
7. **Unit test**: every `StudioAction` has a `TextFocusPolicy`, and every unmodified activator in every `KeymapProfilePreset` is `yieldToTextInput`. This catches future regressions statically.

---

## B. The AI feature: what exists and why it's "completely broken"

### B.1 Inventory of everything AI-related

**Flutter**

| Component                                               | What it actually does                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         | Evidence                                                                                                                                                   |
| ------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `AiCoProducerDrawer` / `_AgentTurnCard`                 | Mode pills, 3 hard-coded quick prompts, a history list (newest first, **not a chat transcript**), one prompt `TextField`, a SEND button. Each card shows `[mode] prompt`, the reply (falls back to `'Completed tool trace.'`), tool trace lines, a 7-line code preview, and an "Apply Validated Composition to Script" button that calls `controller.loadScript(proposedCode)`, i.e. **wholesale replacement of the master source**. It ignores `isError`, shows no diff, has no reject/undo, no streaming, and no in-flight indicator beyond disabling SEND. | `FS/src/features/visualizers_and_collab/visualizers_collab_and_agent_panel.dart:790-1189` (quick prompts :806-810, apply :1151-1153, reply fallback :1100) |
| `runCoProducerAgent`                                    | Sends `{cmd: run_co_producer_agent, prompt, mode}`. **It does not send the model, endpoint, conversation id, history, active file, or workspace.**                                                                                                                                                                                                                                                                                                                                                                                                            | `FS/src/core/bridge/tona_studio_collab_tracks_part.dart:444-458`                                                                                           |
| `TonaRustBridge.executeCommand`                         | Native: `executeNativeCommandSync`, a **synchronous FFI call on the UI isolate**. Web: HTTP POST `/api/vibe/command` with a **3500 ms timeout**.                                                                                                                                                                                                                                                                                                                                                                                                              | `FS/src/core/bridge/tona_rust_bridge.dart:78-108` (timeout :92)                                                                                            |
| `_applyBridgeResponse` `agent_reply` / `error`          | Builds an `AgentChatTurn` from `reply`, `proposed_code`, `tool_trace`, `model`. Transport errors only set `_lastStatusBanner`, so no turn is recorded and the user's prompt is lost (the field was already cleared).                                                                                                                                                                                                                                                                                                                                          | `FS/src/core/bridge/tona_studio_controller.dart:1091-1112`                                                                                                 |
| `AgentChatTurn`, `AgentToolTraceEntry`, `AgentTaskMode` | Models. The trace mapping falls back from `tool_name/arguments_json` to the Rust `tool/detail/status`, so it works.                                                                                                                                                                                                                                                                                                                                                                                                                                           | `FS/src/core/models/studio_bridge_events.dart:214-263`, `studio_models.dart:310-336`                                                                       |
| `AgentMutationPanel` (style sliders)                    | **No LLM at all.** Local Dart heuristics: slider → `euclidHits = 3 + density*5`, `tension ≥ .65 ? 'm9' : 'm7'`; commit appends the literal `clap.euclid(N, 8)\n<target>.play([chord])` through `_appendOrReplaceStatementInScript`. "Audition" only toggles a cue flag. A Rust `PreviewStyleMutation`/`MutateTrackStyle` (`AgentBootstrapper::mutate_track_style`, deterministic) also exists, but the commit path goes through the Dart heuristic.                                                                                                           | `FS/src/core/bridge/tona_studio_sampler_part.dart:657-708`; `tona_studio_deeplink_jj_part.dart:425-503`; `VS/agent_bootstrap.rs:376`                       |
| Preferences → "AI Co-Producer" tab                      | Endpoint (default `http://127.0.0.1:8642`), model (`'auto'`), `autoGenerateAuditionSnippet`, `streamTokenSpeed`. **None of these is read by the controller or sent to Rust (dead settings).** Model discovery uses `dart:io HttpClient`, which **throws on web**.                                                                                                                                                                                                                                                                                             | `FS/src/core/models/studio_preferences_models.dart:683-724`; `FS/src/features/preferences/preferences_modal.dart:3,103-140,769-880`                        |
| Keymap `toggleCoProducerAi` (⌥⌘P) and header "AI" pill  | Only toggle the drawer                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        | `keymap_controller.dart`, `live_studio_app_shell.dart:574-582`                                                                                             |

**Rust**

| Component                                                                                                                                                                                                                      | What it actually does                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 | Evidence                                                                                                                      |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| `StudioBridgeRequest::RunCoProducerAgent{prompt, mode}` → `prepare_coproducer_turn` + `finish_coproducer_turn`                                                                                                                 | Renders the user-turn template (master-source diagnostics only), drops the lock, then calls `execute_developer_agent` **synchronously**                                                                                                                                                                                                                                                                                                                                                                                                                                                               | `VS/ffi.rs:210,581-594`; `VS/ffi_workspace_ext.rs:456-514`                                                                    |
| `finish_coproducer_turn`                                                                                                                                                                                                       | Reads `raw["reply"]` or `raw["message"]`, plus `raw["model"]` and `raw["code"]`. **`execute_developer_agent` never emits `reply`, `message`, or `model`.** It emits `text` and `backend`.                                                                                                                                                                                                                                                                                                                                                                                                             | `VS/ffi_workspace_ext.rs:484-513` vs `VS/agent_tools.rs:968-980,1026-1038,1049-1056`                                          |
| `execute_developer_agent`                                                                                                                                                                                                      | On **every turn**: build a new tokio current-thread runtime and a new `AgyBridge` (native local harness child process); a new agent with `enabled_tools(vec![])` plus 9 custom tools; a single `agent.chat(prompt)` with a 90 s timeout per model; loop over **every** discovered model on failure; shut the agent down. Throws away all conversation state.                                                                                                                                                                                                                                          | `VS/agent_tools.rs:863-1057`                                                                                                  |
| Task mode                                                                                                                                                                                                                      | **Ignored.** The system prompt is hard-coded to `AgentTaskMode::Compose`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             | `VS/agent_tools.rs:872-878`                                                                                                   |
| Context given to the model                                                                                                                                                                                                     | Only the master `guard.source` (in the system prompt) plus BPM/root/scale. **The `TonaWorkspace.track_sources` files are not included and no tool can read them.**                                                                                                                                                                                                                                                                                                                                                                                                                                    | `VS/ffi_workspace_ext.rs:467-473`, `VS/agent_tools.rs:872-878`                                                                |
| Tools (`#[llm_tool]`): `search_dsp_modules`, `inspect_studio_graph`, `get_scale_notes`, `lint_mix_topology`, `compile_tonalang`, `surgical_edit_param`, `surgical_edit_track`, `render_ab_audition_diff`, `submit_composition` | All **stateless**. Every one takes the full source **as an LLM argument** (`code`, `track_source`, `before_source`, `after_source`), so the model has to echo the whole file back. The "edit" tools return `new_source` JSON and **never touch the workspace, revision log, or runtime**. `lint_mix_topology` is partly substring matching (`"cutoff: 20.hz"`, `"kick > comp"`).                                                                                                                                                                                                                      | `VS/agent_tools.rs:204-274,321-859`                                                                                           |
| Turn result                                                                                                                                                                                                                    | Either the `submit_composition` payload, or a fallback that regex-scrapes a `json` fenced block, the first `{…}`, or a `tona` fenced block from free text. If nothing parses, **`code` = the unchanged current source**. On total failure it also returns `code: current_code`. `"> master"` is replaced with `"> out"` by string substitution.                                                                                                                                                                                                                                                       | `VS/agent_tools.rs:645,983-1038,1049-1056`                                                                                    |
| Global state                                                                                                                                                                                                                   | `static SESSION_TOOL_TRACE` and `CURRENT_SUBMISSION` are process-global, so concurrent turns (server threads, `@Agent` comments) corrupt each other's traces and submissions                                                                                                                                                                                                                                                                                                                                                                                                                          | `VS/agent_tools.rs:43-79`                                                                                                     |
| Endpoint / model resolution                                                                                                                                                                                                    | `GEMINI_API_BASE_URL` env, else TCP-probe the hard-coded ports `[8658, 8642, 8650, 8655, 8656, 8660]`, else fall back to `127.0.0.1:8658`. Models come from env (`TONA_AGENT_MODELS`, `TONA_AGENT_MODEL`, `OPENAI_MODEL`, `GEMINI_MODEL`) or a hand-rolled HTTP/1.1 `GET /v1/models` with 250 ms timeouts. They're sorted by substring heuristics (`raw-thoughts`+`no-safety`, then `fast`/`cheap`). There are no hard-coded model names, but there is a hard-coded port list and a placeholder key `"__agy_proxy_auth__"`.                                                                           | `VS/agent_tools.rs:22-23,81-167,919-923`                                                                                      |
| `unsafe { std::env::set_var("GEMINI_API_BASE_URL"/"GEMINI_BASE_URL") }` on every turn                                                                                                                                          | This is unsound in a multi-threaded process (Flutter engine and audio threads). agy-bridge's own docs warn against it, and it's redundant because `GeminiConfig.base_url` is set anyway.                                                                                                                                                                                                                                                                                                                                                                                                              | `VS/agent_tools.rs:882-886`                                                                                                   |
| Prompts (`md-tmpl`)                                                                                                                                                                                                            | `crates/tonalang/prompts/coproducer_system.tmpl.md` and `coproducer_user_turn.tmpl.md` are used. Root `prompts/agent_system.tmpl.md` and `prompts/tools.tmpl.md` are **unused** (only referenced in `docs/design/tona_flutter_live_studio.md`).                                                                                                                                                                                                                                                                                                                                                       | `VS/prompts.rs:13-14`                                                                                                         |
| `@Agent` comment pins `handle_agent_comment_mention`                                                                                                                                                                           | **Fake agent.** It renders an md-tmpl prompt and **never sends it to any LLM**; `rendered_prompt` is only stored. The edit comes from **keyword branches on the comment text**: `riser`/`sweep` appends a fixed `lpf(from: 220.hz, to: 4800.hz, dur: 4.bars)`; `sidechain`/`duck` splices in a fixed `DrumMachine` + `Compressor`; otherwise it scales the first cutoff/gain/drive value from the spectral centroid, and `highpass`/`hpf` (with `"120"`) inserts a `HighPass`. It also appends comments like `// [Agent: 300 Hz mud attenuation applied]`. Called from `rbac_and_offline.rs:271,301`. | `VS/collab/comments.rs:262-510` (branches :364-462)                                                                           |
| `tona_server` `/api/agent/chat` (also `/api/copilot/chat`), `/api/agent/status`, `/api/agent/lint`                                                                                                                             | `chat` calls the same `execute_developer_agent` (stateless, sync per request thread). `status` returns a **hard-coded 6-tool list** (the registry has 9) and a literal "138 registered DSP modules".                                                                                                                                                                                                                                                                                                                                                                                                  | `VS/bin/tona_server.rs:422-503`                                                                                               |
| Feature gating                                                                                                                                                                                                                 | `agent_tools`, `prompts`, `ffi*`, `collab` are `#[cfg(feature = "server")]`. The `wasm` build has no agent.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           | `VS/lib.rs:7-38`; `crates/tonalang/Cargo.toml` (`server` pulls `agy-bridge 0.16.2`, `llm-tool 0.10`, `md-tmpl 0.10`, `tokio`) |
| Tests                                                                                                                                                                                                                          | Rust tests cover the tools and templates only (`tests/agent_tools_test.rs`, `tests/agent_md_tmpl_and_tools_test.rs`). **Nothing tests `RunCoProducerAgent` → `finish_coproducer_turn` key mapping**, and **no Flutter test exercises the drawer send/reply/apply flow**.                                                                                                                                                                                                                                                                                                                              | `rg`                                                                                                                          |

### B.2 End-to-end trace of one chat message

```
SEND tap ─► _promptController.clear(); controller.runCoProducerAgent(text)        (panel.dart:1007-1010)
  └─► bridge.executeCommand({cmd: run_co_producer_agent, prompt, mode})            (collab_tracks_part.dart:450)
       ├─ NATIVE: executeNativeCommandSync ─► tona_studio_execute_command_json      (UI ISOLATE BLOCKED)
       └─ WEB:    POST /api/vibe/command, 3.5 s timeout                             (ALWAYS TIMES OUT ─► banner, turn lost)
            └─► StudioBridgeRequest::RunCoProducerAgent ─► prepare_coproducer_turn  (ffi.rs:581)
                 └─► execute_developer_agent(turn, master_source, bpm, root, scale) (mode dropped; Compose hard-coded)
                      ├─ unsafe set_var(GEMINI_*); probe ports; GET /v1/models
                      ├─ for model in ALL models: new AgyBridge ─► spawn native harness ─► agent.chat() ≤90 s
                      │     tools get `code` from the LLM; edits only produce JSON, never applied
                      └─ return {status, text, code, backend, tools_called}   ← keys: text/backend
                 └─► finish_coproducer_turn reads reply|message|model         ← MISMATCH ⇒ reply="", model="discovered"
       ◄─ {status: agent_reply, reply: "", proposed_code: <new or UNCHANGED source>, tool_trace, model: "discovered"}
  └─► AgentChatTurn inserted at top ─► card: "Completed tool trace." + Apply button (even on error)
Apply ─► controller.loadScript(proposedCode)   ← whole-file replace of master; workspace tracks / OT / revision attribution bypassed
```

### B.3 Where it breaks (root causes, ordered by impact)

1. **The reply text is always empty** because of the key mismatch (`text` vs `reply`/`message`), and errors look like successes (`isError` is never rendered). Every turn shows **"Completed tool trace."** plus an "Apply Validated Composition" button, and on failure that button holds the _unchanged_ script. To the user it's "something else", not a chat.
2. **Web always fails**: the 3.5 s HTTP timeout is much shorter than any LLM turn (10-90 s), so it becomes `HTTP bridge transport error: TimeoutException`, the status banner shows, and the prompt is lost. Prefs model discovery uses `dart:io` and also throws on web. Mobile can't spawn the native harness child process at all.
3. **Native freezes the UI**: a synchronous FFI call runs `tokio::block_on` on the Flutter UI isolate for up to 90 s × N models, so no spinner and no repaint. Audio/telemetry ticks driven from Dart stall too.
4. **It isn't a conversation**: there's a new `AgyBridge`, harness process, and agent per turn, with no conversation id or history. Each message is a cold one-shot.
5. **The agent can't see or change the project**: it only gets the master source in the prompt, can't access the workspace track files, its tools are stateless echo-the-file functions, and edits are never applied, compile-checked against the workspace, hot-reloaded, or diffed. The user has to press Apply, which replaces the whole master file outside the collab OT/revision log (no agent attribution, no jj snapshot).
6. **Settings are ignored**: the task-mode pill is ignored (Compose is hard-coded), and the Preferences endpoint and model are ignored. The model is picked by port probing and name-substring heuristics.
7. **The other "AI" features are fake**: `@Agent` comment pins are keyword branches with an unused rendered prompt, and the `AgentMutationPanel` is Dart arithmetic plus fixed statement templates.
8. **Unsound and racy plumbing**: `unsafe set_var`, process-global trace/submission statics, the hand-rolled HTTP client, and silent `let _ =` drops (e.g. `agent.shutdown()` timeout and stream read errors in `discover_llm_models`), which go against the "never ignore errors" rule.

### B.4 Real vs. fake

| Feature                                                                                                                          | Status                                                                      |
| -------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------- |
| agy-bridge LLM call with `#[llm_tool]` tools (native, when an OpenAI-compatible LLM proxy and native harness binary are present) | **Real**, but one-shot, blocking, with broken result mapping                |
| Tool implementations: module search, graph inspect, scale notes, compile diagnostics, value-scrub edit, A/B RMS render           | **Real compute**, but stateless and not applied                             |
| `lint_mix_topology`                                                                                                              | **Half real**: substring heuristics plus a real `AudioAnalyzer::lint_graph` |
| Chat transcript / multi-turn                                                                                                     | **Missing**                                                                 |
| Streaming tokens / tool-call trace live                                                                                          | **Missing**: the trace is gathered after the fact from a global static      |
| Code changes applied "on the fly", hot-reload, diff                                                                              | **Missing**: manual whole-file Apply                                        |
| Task mode                                                                                                                        | **Fake**: UI-only                                                           |
| Preferences endpoint/model                                                                                                       | **Fake**: dead settings                                                     |
| Web AI                                                                                                                           | **Broken**: 3.5 s timeout                                                   |
| `@Agent` comment pins                                                                                                            | **Fake**: keyword-regex "agent", no LLM                                     |
| Style mutation sliders ("Agent")                                                                                                 | **Fake AI**: deterministic Dart template                                    |
| `/api/agent/status` tool list                                                                                                    | **Stale hard-coded** list (6 of 9 tools, literal module count)              |

### B.5 agy-bridge 0.16.2 API: the right way to run it

Source: `agy-bridge` crate registry source. Default feature `native` spawns the external native harness binary resolved from its configured harness path environment variable, build-embedded fallback path, or `PATH` (`src/runtime/native/process.rs:42-90`).

- `AgyBridge::builder().build()?` is `Clone` (it wraps an `Arc<Runtime>`). **Build it once per process** and keep it.
- `bridge.agent(AgentConfig::builder().model(m).system_instructions(..).gemini(GeminiConfig{base_url, api_key, ..}).capabilities(CapabilitiesConfig::builder().enabled_tools(vec![]).enable_subagents(false).build()).policies(..).session_continuation_mode(SessionContinuationMode::CreateOrResume).build()).tools(registry).await?` returns an `AgentHandle`. **Keep one handle per chat session** and reuse it across turns. It keeps history: `history()`, `turn_count()`, `clear_history()`, `conversation_id()`, `total_usage()`.
- `agent.chat(content).await?` returns a `ChatResponseHandle`. For streaming, use `handle.receive_chunks()` (`StreamChunk::{Text, Thought, ToolCall}`), or `take_event_stream()` (`ResponseEvent::{TextChunk, ThoughtChunk, ToolCall, ToolResult}`), or the separate `take_text_stream()` / `take_tool_call_stream()` / `take_step_stream()`. Finish with `handle.text().await` → `ChatResult{text, usage, structured_output}`. `agent.cancel()` stops a turn.
- Tools can take `ctx: &ToolContext` (llm-tool 0.10: `with_shared_state`, typed extensions, `with_conversation_id`). Inject an `Arc<StudioSession>` there so tools operate on the **live** workspace instead of LLM-echoed source. That also removes the global statics.
- `response_schema` / `get_last_structured_output_as::<T>()` give a typed final answer instead of regex-scraping JSON.
- `agy_bridge::env_var` reads `.env` overlays **without** `set_var`. Pass `base_url`/`api_key` only through `GeminiConfig`.

### B.6 Target design

**UX: chat panel (replaces `AiCoProducerDrawer`)**

- A real chronological transcript (oldest at the top, auto-scroll) with user and assistant bubbles. Tokens stream into the assistant bubble, and a "thinking…" row is collapsible.
- Each tool call is a collapsed row (`📄 read_file tracks/02_bass.tona`, `✏️ replace_range …`, `✅ compile_check 0 errors`) that expands to show args and result.
- A per-turn **change set card**: a unified diff per file (old/new, side by side on desktop) with **Apply**, **Reject**, and **Audition** buttons. Audition renders a cue-bus A/B through the existing `AuditionMergeConflictSide`/cue path. There's a Mode toggle: "Auto-apply (live)" vs "Propose". In live mode, edits land immediately and the card offers **Undo** (jj op revert).
- A stop button (`agent.cancel`), a model chip that shows the model actually used, error bubbles in red, and token/usage in a footer. Mode pills feed the system prompt for real.
- The prompt field uses the `StudioTextField` from part A (Enter sends, Shift+Enter adds a newline, Esc unfocuses).

**Rust: `VS/agent/` module split, each file under 1200 lines**

- `session.rs`: `AgentSessionManager { bridge: AgyBridge, sessions: HashMap<SessionId, AgentSession> }`, where `AgentSession { handle: Agent, studio: Arc<StudioSessionState>, pending: Option<ChangeSet>, trace: Vec<ToolTraceEntry> }`. It's per-session and has no globals.
- `tools.rs`: `#[llm_tool]` functions taking `ctx: &ToolContext`, which resolves `Arc<StudioSessionState>`:
  - `list_files() -> [{path, bytes, revision}]` and `read_file(path, start_line?, end_line?)` over `TonaWorkspace` (master plus `track_sources`)
  - `replace_range(path, base_revision, start_byte, end_byte, text)` and `apply_surgical_edit(path, base_revision, find_exact, replace)`: they go through the **same** `ApplyWorkspaceSurgicalEdit` / collab `transform_span_edit` path as human edits, attributed to an `agent:<session>` peer (`collab/presence.rs` already has an `Agent` role). A stale `base_revision` is rebased via OT or rejected with a typed error.
  - `compile_check(path?) -> diagnostics` against the workspace after the edit, and `hot_reload()` (quantized `load_graph`)
  - `render_audition(path?, start_beat, bars)` (A/B RMS/LUFS/spectral summary), `query_module_registry(query)`, `get_scale_notes`, `get_lens_summary()` (instruments, sections, tempo map, arrangement clips from `TonaDocumentLens`/`StudioStateSnapshot`), `lint_mix_topology`
  - `submit_turn(summary)` as a typed `response_schema`, replacing the regex scraping
- `stream.rs`: maps `ResponseEvent` to `AgentStreamEvent` (a serde-tagged enum: `TextDelta`, `ThoughtDelta`, `ToolCallStarted{id,name,args}`, `ToolResult{id,ok,summary}`, `ChangeSetUpdated{files:[{path, before_rev, after_rev, unified_diff}]}`, `TurnFinished{usage, model}`, `Error{kind, message}`).
- Config: one canonical `AgentEndpointConfig { base_url, model }` comes from Preferences, is sent with `StartAgentSession`, and is validated. If it's missing, fail loudly with a typed error: no port probing, no substring model ranking, no placeholder keys, no `set_var`. Model discovery uses `/v1/models` through a proper client (`reqwest` is already transitively in agy-bridge).

**Transport**

- **Server/web**: `tona_server` gets `POST /api/agent/sessions` (start), `POST /api/agent/sessions/{id}/turns` (send), `GET /api/agent/sessions/{id}/events` (**SSE**) or messages over the existing `/ws/session/<hash>`, and `POST …/cancel`, `…/changesets/{id}/apply|reject`. The tokio multi-thread runtime is shared and created once. The HTTP 3.5 s timeout no longer applies to agent calls.
- **Native**: the same Rust `AgentSessionManager` runs on a background tokio runtime. FFI exposes `tona_agent_start/send/cancel` returning immediately, and events come back through a Dart `NativeCallable.listener` callback (or a `ReceivePort` via `Dart_PostCObject`). As a simpler interim step, run an embedded local `tona_server` and reuse the web SSE path. **Never** call it through `executeNativeCommandSync`.
- Dart: an `AgentChatController` (a separate `ChangeNotifier` part file) holds `List<AgentChatMessage>` (a sealed class: `UserMessage`, `AssistantMessage` with streaming buffer, `ToolCallMessage`, `ChangeSetMessage`, `ErrorMessage`) and consumes a `Stream<AgentStreamEvent>`.

**Safety**

- Edits only go through the revision/OT log as `agent:<id>`, then jj snapshot per applied change set (`create_named_bookmark_snapshot`) and undo = checkout or revert. RBAC goes through `RoleEnforcedCollabGateway` (CommentOnly peers need Producer approval, which already exists for `@Agent`).
- Workspace path allowlist (only `TonaWorkspace` files), max edit size per call, compile-gate before hot-reload, and the existing untrusted-code/request sanitization in prompts.
- Prompts stay concise (caveman style) in `crates/tonalang/prompts/*.tmpl.md`. Delete or merge the unused root `prompts/agent_system.tmpl.md` and `tools.tmpl.md`.

### B.7 Phased tasks

**Phase 0: stop the bleeding (small, testable)**

1. Fix the `finish_coproducer_turn` key mapping by replacing the untyped `serde_json::Value` result with a typed `AgentTurnOutcome` struct, so `text→reply` and `backend→model` can't drift. Render `isError` in red. Hide Apply when `proposed_code == current source`. Add Rust test `run_co_producer_agent_maps_reply_model_and_error` (fake tool registry / mock runtime) and Flutter test "agent_reply renders reply text, error state, and no Apply on unchanged code".
2. Honor `mode` by passing it into `render_coproducer_system_prompt`. Send prefs `endpointUrl`/`modelName` in the request and remove the port probing and the substring sort. Remove the `unsafe set_var`.
3. Web: give agent commands their own long-timeout path (temporary). Replace the prefs `dart:io HttpClient` with `package:http`.
4. Native: don't block the UI isolate. As an interim step, run the agent command in `Isolate.run` with its own FFI handle, or route through the embedded server.

**Phase 1: real session and streaming** 5. Add `AgentSessionManager` with a single `AgyBridge` and a persistent `AgentHandle` per session. Delete `SESSION_TOOL_TRACE`/`CURRENT_SUBMISSION` globals (trace comes from stream events). 6. Add the SSE endpoints in `tona_server`, the native callback FFI, the Dart `AgentChatController` and chat transcript UI, the cancel button, and usage/model chips.

**Phase 2: project-aware tools** 7. Add ctx-based `list_files`/`read_file`/`replace_range`/`apply_surgical_edit` (revision-checked, OT, `agent:` peer), plus `compile_check`, `hot_reload`, `get_lens_summary`, `query_module_registry`. Remove the echo-the-source tool args and the regex/`> master` string fixes. 8. Add change-set accumulation per turn with diffs (`similar` crate), Apply/Reject/Audition, live mode, jj snapshot, and undo.

**Phase 3: replace the fakes** 9. `@Agent` comment pins run a real agent turn scoped to the anchored track and timeline window. Delete the keyword branches in `comments.rs:364-462`. 10. `AgentMutationPanel` either becomes "ask the agent with slider-derived constraints" or gets renamed honestly ("Style Macros") and routed through Rust `MutateTrackStyle` (SSOT), deleting the Dart heuristic in `tona_studio_sampler_part.dart:657-708`. 11. `/api/agent/status` lists tools from `create_tonalang_tool_registry()` and the module count from the registry.

**Phase 4: hardening** 12. Live gated e2e test (LLM endpoint env) covering a multi-turn edit, compile-check, hot-reload, diff, and undo. Use a LibAFL/Nautilus grammar harness for `replace_range` OT rebasing against concurrent human edits. Lint gate against `set_var`, global agent statics, and untyped `serde_json::Value` turn results.
