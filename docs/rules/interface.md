# Rules: interface

`crates/ui`, `crates/frontend`, `crates/i18n`. Design: ARCHITECTURE.md §7. Slint 1.19.

## Building a screen

- **Everything clickable is a `Pressable`, or built on one.** It carries the keyboard, the ring, the accessible name, the tooltip, the long press and the 44 px target. A bare `TouchArea` has none of them. An icon-only control sets `name`. `kit/pressable.slint`
- **A list of rows is one Tab stop.** `RovingList` moves the ring with the arrows; its rows set `tab-stop: false`. `RovingList`
- **No colour, size or duration is typed in a component.** They come from `Theme` by role, so a theme or the text size repaints everything. After a change to a token run `scripts/contrast.py`. `theme.slint`
- **A form is a `FormDialog`, a question a `QueryDialog`.** The first field takes the keyboard in `opened`, never in the field's own `init`, which runs too early. A press outside does nothing: a form would lose what was typed. `kit/overlays.slint`
- **Settings and Admin are pages on every host**, on one shell. Only one is open at a time. A form's sections go in `PageScroll`, which keeps them to their measure. `page.slint`, `PageShell`
- **A setting applies at once, and Undo brings back what a press took away.** There is no Save. A text field is taken when the focus leaves it; `take_fields` takes the last one before the app can end. `settingsui.rs`
- **The stream viewer is a window on the desktop and a page on a phone.** The rest of the app calls `Viewer`'s methods and never the window. `viewers::Surface`
- **Slint's globals are per window.** Everything a window's `Theme` needs goes through one place; a window made without it has the wrong look. `Look::push`
- **A handler written where a component is used replaces the component's own.** `clicked =>` on a row whose component already has one silently turned the row off. A component that is used with a handler has none itself. `LicenseEntry`
- **A window says `no-frame` itself.** Slint sets the frame from that property every time a window's properties change, over what winit made it with: Windows and X11 drew the system's title bar above ours. `main.slint`, `viewer.slint`
- **What takes a drag in the title strip pins the window while the pointer is on it.** macOS moves a window by anything in its title bar, before we hear of the press. `WindowLogic.pin`
- **A tooltip is posted, not drawn.** As a child of its control it would sit under whatever is declared later. Every window ends with a `TipLayer`. `Tip.show`
- **A hold is not also a tap.** After a long press the finger's release must do nothing, in the row and in what the row contains. `Pressable`, `RowFrame.held`
- **What fades out must also stop taking taps.** `opacity: 0` still does. Set `visible: false` too.
- **Clear of the bars and the keyboard.** A page that fills the window uses the window's inset rectangle. `edge-top`, `host-inset-*` in `main.slint`

## The chat

- **The chat follows the newest message by the reader's input, never by the scroll position.** A `ListView` rewrites its own position when its estimate of unseen rows moves. Any change there runs `tools/chat-scroll-sim`. `ChatPane`, ANDROID D66
- **Never scroll from a `changed` handler on what the list estimates.** It chains into Slint's "long callback chain". Set `follow-pending` and let the bounded timer do it. `changed visible-height` is the one exception. `chat.slint`
- **A row builds only its own kind, with `if`, not `visible`.** An invisible child still gives the list its minimum width, and one long message then makes the list scroll sideways. `chat.slint`
- **Row ids are unique across conversations.** Pictures and GIFs are keyed by them, and conversations swap models. `AppState::next_row_id`
- **A row carries no picture.** The pane asks `chat-picture` for the rows it built, and its handler touches the store only: it runs inside Slint's drawing. Bytes come and go with the row. `pictures::insert`, `pictures::remove`
- **The roster is rebuilt once per pass, and only on screen.** What brings the main screen back calls `flush_roster`; a speaking edge touches one row. `update_user_list`, `refresh_voice_row`

## Slint, as it behaves

- **A binding on a `pure` callback is cached** until a Slint property it reads changes. Key such a call on the row's own data, never on its index. `Logic.user-drag-data`
- **`invoke_from_event_loop` takes a `Send` closure.** Do not capture the windows; read what you need inside `with_current`.
- **A layout child's `y` is ignored.** Wrap it in a `Rectangle`. Ids inside an `if` cannot be seen from outside. `z` takes a number literal only.
- **A height taken from a layout's `preferred-height` counts wrapped text as one line.** Take the `Text`'s own `preferred-height`. A layout inside a `ScrollView` needs `alignment: start`, or a tall window spreads its rows.
- **A text that neither wraps nor elides is as wide as all of itself.** A label wraps, a name elides. A child's `max-width` also caps the layout around it.
- **Fluent scroll views do not pan under a finger.** Bind `mouse-drag-pan-enabled: Theme.touch`. The style is fluent on every platform.
- **A field loses its selection when it loses the focus.** What opens over it reads the offsets first and edits on the host's side. `app_core::composer`
- **A drag's `DragArea` is the row's parent**, or it never sees the moves. A file dropped from the system comes through winit, whose hook may be set once per window. `sidebar.slint`, `repaint_on_reveal`
- **A right-click on formatted text opens nothing.** `StyledText` takes every press. The header, the gutter and the margin open the menu.

## Words

- **Every string is in all three catalogs** (en, es-AR, pt-BR). One that Slint shows is also a name in `tr.slint`, with no text there. The build fails when a catalog lacks it. `fill_tr_from_ftl`
- **Draw a symbol, do not type it.** The embedded Open Sans has no arrows, triangles, dots or check marks, and what a system falls back to differs. Use a Lucide icon or say it in words. `crates/ui/fonts/README.md`
- **The tray's menu says a state in words.** No system draws its check marks, and each change rebuilds the menu, so nothing is set when nothing it shows changed. `tray::sync`
- **A new screen has an entry in `tools/ui-harness/src/screens.rs` and its Tab order in `tests/orders/mod.rs`.** The tests then hold it to the rest: Enter or Space acts on every stop, no control is nameless, Escape closes the top, focus goes back to what opened it, nothing pressed is under 44 px on a phone or 24 on a desktop.
