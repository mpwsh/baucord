//! The app's real windows with no screen: drawn by Slint's software
//! renderer into a buffer, on a clock the caller moves, and fed the
//! same key and pointer events a window gets.
//!
//! Three uses:
//!
//! - **Renders.** [`screens::SCREENS`] names every screen with the data
//!   to fill it; the binary writes each as a PNG at the two sizes the
//!   layouts are checked at ([`SIZES`]).
//! - **The keyboard.** [`Harness::focus`] says which control has it,
//!   [`Harness::tab_order`] where Tab goes (`tests/`).
//! - **What is there.** [`Harness::controls`] lists what a screen reader
//!   finds, [`Harness::targets`] what a finger can hit and how big it is.
//!
//! The host's half (`crates/frontend`) is not here: a test sets `State`
//! itself, and hooks the `Logic` callbacks it wants to hear.
//!
//! What it cannot show: `transform-rotation` (the software renderer
//! ignores it) and colour emoji (its text stack has none).

mod generated {
    #![allow(clippy::all, clippy::pedantic, unused, missing_debug_implementations)]
    slint::include_modules!();
    include!(concat!(env!("OUT_DIR"), "/fill_tr.rs"));
    include!(concat!(env!("OUT_DIR"), "/listen.rs"));

    pub(crate) fn speak(tr: &Tr<'_>) {
        fill_tr(tr);
    }
}

pub mod screens;

use std::{
    cell::Cell, cell::OnceCell, cell::RefCell, fs, io, ops::ControlFlow, path::Path, rc::Rc,
    time::Duration,
};

pub use generated::*;
pub use i_slint_core::items::AccessibleRole;
use i_slint_core::{
    accessibility::AccessibleStringProperty,
    item_tree::{ItemWeak, ParentItemTraversalMode},
    items::{Clip, Flickable, FocusScope, ItemRc, TextInput, TouchArea},
    lengths::LogicalPoint,
    window::WindowInner,
};
pub use slint::platform::Key;
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType},
        Platform, PointerEventButton, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition, PhysicalSize, PlatformError, SharedString,
};

/// The desktop's default window.
pub const DESKTOP: (u32, u32) = (1000, 640);
/// A phone held upright.
pub const PHONE: (u32, u32) = (390, 844);
/// The sizes every layout change is looked at in.
pub const SIZES: [(u32, u32); 2] = [DESKTOP, PHONE];

/// One frame of the clock.
const FRAME_MS: u64 = 16;

thread_local! {
    static NOW_MS: Cell<u64> = const { Cell::new(0) };
    static DRAWN: Cell<u64> = const { Cell::new(0) };
    /// The window Slint asked the platform for last: a component's own.
    static LAST_WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
}

/// What the interface asked of its host: every callback of its globals,
/// as `name(arguments)`.
#[derive(Clone, Default)]
pub(crate) struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    pub(crate) fn push(&self, name: &str, args: &[String]) {
        self.0
            .borrow_mut()
            .push(format!("{name}({})", args.join(", ")));
    }
}

/// An argument of a callback, short enough to compare with.
pub(crate) trait Said {
    fn said(&self) -> String;
}

macro_rules! said {
    ($($kind:ty => $say:expr,)*) => {
        $(impl Said for $kind {
            fn said(&self) -> String {
                #[expect(clippy::redundant_closure_call, reason = "one arm per type")]
                ($say)(self)
            }
        })*
    };
}

said! {
    i32 => |v: &i32| v.to_string(),
    f32 => |v: &f32| format!("{v:.2}"),
    bool => |v: &bool| v.to_string(),
    SharedString => |v: &SharedString| format!("{v:?}"),
    // The row's own number says which it is.
    ChatRow => |v: &ChatRow| v.row_id.to_string(),
    SettingsField => |v: &SettingsField| format!("{v:?}"),
    WindowEdge => |v: &WindowEdge| format!("{v:?}"),
    slint::DataTransfer => |_: &slint::DataTransfer| "a person".into(),
}

/// Slint's platform is per thread, so each test (a thread of its own)
/// has its own clock and windows.
struct Headless;

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        LAST_WINDOW.with(|w| *w.borrow_mut() = Some(Rc::clone(&window)));
        Ok(window)
    }

    fn duration_since_start(&self) -> Duration {
        Duration::from_millis(NOW_MS.with(Cell::get))
    }
}

/// A rectangle in window coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Area {
    fn of(item: &ItemRc) -> Self {
        let geometry = item.geometry();
        let LogicalPoint { x, y, .. } = item.map_to_native_window(geometry.origin);
        Self {
            x,
            y,
            width: geometry.width(),
            height: geometry.height(),
        }
    }

    fn within(self, other: Self) -> Self {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        Self {
            x,
            y,
            width: ((self.x + self.width).min(other.x + other.width) - x).max(0.0),
            height: ((self.y + self.height).min(other.y + other.height) - y).max(0.0),
        }
    }

    fn is_empty(self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }
}

/// An item that has the keyboard.
#[derive(Debug, Clone, PartialEq)]
pub struct Focus {
    /// The element as the .slint files name it, `Component::id`
    /// (`ComposerField::input`); its type when it has no id.
    pub id: String,
    /// What a screen reader calls it: its own accessible name, or that
    /// of the control it is the key handler of.
    pub name: String,
    pub role: AccessibleRole,
    /// What it holds or is set to: a field's text, `true` for a switch
    /// that is on.
    pub value: String,
    pub area: Area,
}

/// Something a screen reader finds and a person acts on.
#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    pub id: String,
    pub name: String,
    pub role: AccessibleRole,
    /// What it holds or is set to: a field's text, `true` for a switch
    /// that is on.
    pub value: String,
    pub area: Area,
}

/// Something a finger or a pointer can press.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub id: String,
    /// The accessible name of the control around it, if there is one.
    pub name: String,
    /// What of it can be hit: cut by what clips it, but not by a view it
    /// can be scrolled into.
    pub area: Area,
}

/// A picture of the window, 8-bit RGB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shot {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl Shot {
    /// # Errors
    /// The file system's, or the encoder's.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let file = io::BufWriter::new(fs::File::create(path)?);
        let mut encoder = png::Encoder::new(file, self.width, self.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&self.rgb)?;
        Ok(())
    }

    /// How many pixels in `area`, `margin` wider on each side, are of
    /// `color`.
    #[must_use]
    pub fn pixels_of(&self, color: [u8; 3], area: Area, margin: f32) -> usize {
        let from = |at: f32| (at - margin).max(0.0) as u32;
        let to = |at: f32, most: u32| ((at + margin).max(0.0) as u32).min(most);
        let mut count = 0;
        for y in from(area.y)..to(area.y + area.height, self.height) {
            for x in from(area.x)..to(area.x + area.width, self.width) {
                let at = ((y * self.width + x) * 3) as usize;
                count += usize::from(self.rgb[at..at + 3] == color);
            }
        }
        count
    }
}

/// The app's window, shown and drawn once.
pub struct Harness {
    pub ui: MainWindow,
    /// A stream in a window of its own, on the screen that is one.
    pub viewer: OnceCell<StreamViewerWindow>,
    /// The window the events go to: the main one, or the stream's.
    front: RefCell<Rc<MinimalSoftwareWindow>>,
    /// The last frame of it; each draw paints over what changed.
    pixels: RefCell<Vec<PremultipliedRgbaColor>>,
    log: Log,
}

impl Harness {
    /// The window at `width`×`height`, in English, on the connect view.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        // An `Err` is the second window of this thread: set already.
        let _ = slint::platform::set_platform(Box::new(Headless));
        let ui = MainWindow::new().expect("the platform makes a window");
        let front = shown(&ui, width, height);
        let harness = Self {
            ui,
            viewer: OnceCell::new(),
            front: RefCell::new(front),
            pixels: RefCell::default(),
            log: Log::default(),
        };
        let (ui, log) = (&harness.ui, &harness.log);
        generated::listen_logic(&ui.global::<Logic>(), log);
        generated::listen_settingslogic(&ui.global::<SettingsLogic>(), log);
        generated::listen_adminlogic(&ui.global::<AdminLogic>(), log);
        generated::listen_windowlogic(&ui.global::<WindowLogic>(), log);
        harness.set_locale("en");
        look(&harness.ui.global::<Theme>(), false);
        harness.ui.global::<State>().set_app_shown(true);
        harness.frame();
        harness
    }

    /// The window at the size of a [`SIZES`] entry, on `screen`.
    #[must_use]
    pub fn on(screen: &screens::Screen, (width, height): (u32, u32)) -> Self {
        let harness = Self::new(width, height);
        // A phone's size gets a phone's rules.
        let phone = width < height;
        harness.ui.global::<State>().set_touch_host(phone);
        harness.ui.global::<State>().set_can_quit(!phone);
        look(&harness.ui.global::<Theme>(), phone);
        if !phone {
            frame_of(&harness.ui.global::<WindowLogic>());
        }
        (screen.open)(&harness);
        harness.settle();
        // Not what the screen asked for as it opened.
        harness.log.0.take();
        harness
    }

    /// Opens a stream in a window of its own and turns to it: events and
    /// shots are that window's from now on.
    ///
    /// # Panics
    /// When there is one already.
    pub fn open_viewer(&self) -> &StreamViewerWindow {
        let viewer = StreamViewerWindow::new().expect("the platform makes a window");
        generated::speak(&viewer.global::<Tr>());
        look(&viewer.global::<Theme>(), false);
        frame_of(&viewer.global::<WindowLogic>());
        generated::listen_viewer(&viewer, &self.log);
        let PhysicalSize { width, height, .. } = self.front().size();
        *self.front.borrow_mut() = shown(&viewer, width, height);
        assert!(self.viewer.set(viewer).is_ok(), "one stream window");
        self.viewer.get().expect("set above")
    }

    /// The words of `locale` (`en`, `es-AR`, `pt-BR`) on the window.
    /// The catalog in use is the process's: tests that change it do not
    /// run beside ones that read the words.
    pub fn set_locale(&self, locale: &str) {
        i18n::set_locale(Some(locale));
        generated::speak(&self.ui.global::<Tr>());
    }

    pub fn resize(&self, width: u32, height: u32) {
        self.front().set_size(PhysicalSize::new(width, height));
        self.settle();
    }

    fn front(&self) -> Rc<MinimalSoftwareWindow> {
        Rc::clone(&self.front.borrow())
    }

    // ── The clock ───────────────────────────────────────────────────

    /// One frame: timers and animations that are due, then a draw.
    pub fn frame(&self) {
        self.draw();
    }

    /// Frames in which something changed and was drawn, so far: a phone
    /// draws the whole screen for each.
    #[must_use]
    pub fn drawn(&self) -> u64 {
        DRAWN.with(Cell::get)
    }

    /// Frames until what an event started is over: a page's slide, a
    /// fade, a list measuring its rows.
    pub fn settle(&self) {
        for _ in 0..40 {
            self.frame();
        }
    }

    fn draw(&self) {
        NOW_MS.with(|n| n.set(n.get() + FRAME_MS));
        slint::platform::update_timers_and_animations();
        let front = self.front();
        let PhysicalSize { width, height, .. } = front.size();
        let mut pixels = self.pixels.borrow_mut();
        let size = (width * height) as usize;
        if pixels.len() != size {
            *pixels = vec![PremultipliedRgbaColor::default(); size];
            front.request_redraw();
        }
        if front.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, width as usize);
        }) {
            DRAWN.with(|n| n.set(n.get() + 1));
        }
    }

    /// The window as it is now, painted anew.
    #[must_use]
    pub fn shot(&self) -> Shot {
        let front = self.front();
        // Told of another way to paint, the renderer forgets what it has
        // painted, and starts over.
        front.request_redraw();
        front.draw_if_needed(|renderer| {
            renderer.set_repaint_buffer_type(RepaintBufferType::NewBuffer);
            renderer.set_repaint_buffer_type(RepaintBufferType::ReusedBuffer);
        });
        front.request_redraw();
        self.draw();
        let PhysicalSize { width, height, .. } = front.size();
        let rgb = self
            .pixels
            .borrow()
            .iter()
            .flat_map(|p| [p.red, p.green, p.blue])
            .collect();
        Shot { width, height, rgb }
    }

    /// What the interface asked of the host since the last time, each as
    /// `name(arguments)`: `start-share(0, 1, false)`.
    #[must_use]
    pub fn heard(&self) -> Vec<String> {
        self.log.0.take()
    }

    // ── Events ──────────────────────────────────────────────────────

    fn dispatch(&self, event: WindowEvent) {
        self.front().dispatch_event(event);
    }

    /// Press and release a key: a [`Key`], or a character.
    pub fn key(&self, key: impl Into<SharedString>) {
        let text = key.into();
        self.dispatch(WindowEvent::KeyPressed { text: text.clone() });
        self.dispatch(WindowEvent::KeyReleased { text });
        self.frame();
    }

    /// `key` with `modifier` held.
    pub fn chord(&self, modifier: Key, key: impl Into<SharedString>) {
        let held: SharedString = modifier.into();
        self.dispatch(WindowEvent::KeyPressed { text: held.clone() });
        self.key(key);
        self.dispatch(WindowEvent::KeyReleased { text: held });
        self.frame();
    }

    pub fn type_text(&self, text: &str) {
        for c in text.chars() {
            self.key(c);
        }
    }

    /// A left click at a point of the window.
    pub fn click(&self, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        self.dispatch(WindowEvent::PointerMoved { position });
        self.dispatch(WindowEvent::PointerPressed { position, button });
        self.frame();
        self.dispatch(WindowEvent::PointerReleased { position, button });
        self.dispatch(WindowEvent::PointerExited);
        self.frame();
    }

    /// A left click on the first element `id` names (`Component::id`)
    /// that is drawn.
    ///
    /// # Panics
    /// When there is none: the id moved, or the screen is another.
    pub fn click_on(&self, id: &str) {
        let LogicalPosition { x, y, .. } = self.middle_of(id);
        self.click(x, y);
    }

    /// The middle of the first element `id` names that is drawn.
    ///
    /// # Panics
    /// When there is none.
    #[must_use]
    pub fn middle_of(&self, id: &str) -> LogicalPosition {
        let mut found = None;
        self.visit(|item| {
            if found.is_none() && ids(item).any(|i| i == id) {
                found = reachable(item);
            }
        });
        let area = found.unwrap_or_else(|| panic!("no element {id} on this screen"));
        LogicalPosition::new(area.x + area.width / 2.0, area.y + area.height / 2.0)
    }

    // ── The keyboard ────────────────────────────────────────────────

    /// What has the keyboard; `None` when nothing does.
    ///
    /// Only an item that says so itself (`has-focus`). A Tab that finds
    /// nobody to take the focus leaves the window pointing at the last
    /// item it asked, which refused: keys still pass through that one
    /// and the scopes around it, so Escape may work by luck, but no
    /// caret shows and what is typed is lost.
    #[must_use]
    pub fn focus(&self) -> Option<Focus> {
        let front = self.front();
        let item = WindowInner::from_pub(&front)
            .focus_item
            .borrow()
            .upgrade()?;
        // The two kinds of item that take the focus.
        let has_focus = item
            .downcast::<FocusScope>()
            .map(|scope| scope.as_pin_ref().has_focus())
            .or_else(|| {
                item.downcast::<TextInput>()
                    .map(|input| input.as_pin_ref().has_focus())
            })?;
        has_focus.then(|| {
            let (role, name, value) = spoken(&item);
            Focus {
                id: id(&item),
                name,
                role,
                value,
                area: Area::of(&item),
            }
        })
    }

    /// The stops Tab makes from here, until it comes back to one it
    /// made before or leaves nothing focused (a `None`, which ends the
    /// walk: that is a lost keyboard).
    #[must_use]
    pub fn tab_order(&self) -> Vec<Option<Focus>> {
        self.walk(Key::Tab)
    }

    /// The same, backwards.
    #[must_use]
    pub fn back_tab_order(&self) -> Vec<Option<Focus>> {
        self.walk(Key::Backtab)
    }

    fn walk(&self, key: Key) -> Vec<Option<Focus>> {
        // By item, not by place: a page scrolls what has the focus into
        // view, and everything else with it.
        let mut items: Vec<ItemWeak> = Vec::new();
        let mut stops = Vec::new();
        loop {
            self.key(key);
            let stop = self.focus();
            let item = WindowInner::from_pub(&self.front())
                .focus_item
                .borrow()
                .clone();
            if stop.is_none() {
                stops.push(stop);
                return stops;
            }
            if items.contains(&item) {
                return stops;
            }
            assert!(stops.len() < 200, "Tab does not come around: {stops:#?}");
            items.push(item);
            stops.push(stop);
        }
    }

    /// How many lists that open over the window are open (a picker's,
    /// the emoji).
    #[must_use]
    pub fn popups(&self) -> usize {
        WindowInner::from_pub(&self.front()).active_popups().len()
    }

    // ── What is there ───────────────────────────────────────────────

    /// Every item of the window and of the popups over it.
    fn visit(&self, mut see: impl FnMut(&ItemRc)) {
        let front = self.front();
        let inner = WindowInner::from_pub(&front);
        let mut roots = vec![inner.component()];
        roots.extend(inner.active_popups().iter().map(|p| p.component.clone()));
        for root in roots {
            let _: Option<()> = ItemRc::new_root(root).visit_descendants(|item| {
                see(item);
                ControlFlow::Continue(())
            });
        }
    }

    /// Everything shown that a person acts on, with what a screen
    /// reader calls it.
    #[must_use]
    pub fn controls(&self) -> Vec<Control> {
        let mut controls = Vec::new();
        self.visit(|item| {
            let role = item.accessible_role();
            if !matches!(
                role,
                AccessibleRole::Button
                    | AccessibleRole::Checkbox
                    | AccessibleRole::Combobox
                    | AccessibleRole::List
                    | AccessibleRole::ListItem
                    | AccessibleRole::RadioButton
                    | AccessibleRole::Slider
                    | AccessibleRole::Spinbox
                    | AccessibleRole::Switch
                    | AccessibleRole::Tab
                    | AccessibleRole::TextInput
            ) {
                return;
            }
            if let Some(area) = reachable(item) {
                controls.push(Control {
                    id: id(item),
                    name: label(item),
                    role,
                    value: value(item),
                    area,
                });
            }
        });
        controls
    }

    /// Everything shown that takes a press.
    #[must_use]
    pub fn targets(&self) -> Vec<Target> {
        let mut targets = Vec::new();
        self.visit(|item| {
            let pressable = item
                .downcast::<TouchArea>()
                .is_some_and(|touch| touch.as_pin_ref().enabled());
            if !pressable {
                return;
            }
            if let Some(area) = reachable(item) {
                targets.push(Target {
                    id: id(item),
                    name: spoken(item).1,
                    area,
                });
            }
        });
        targets
    }
}

/// Shows `component` at that size and takes its window.
fn shown(component: &impl ComponentHandle, width: u32, height: u32) -> Rc<MinimalSoftwareWindow> {
    let window = LAST_WINDOW
        .with(|w| w.borrow_mut().take())
        .expect("the component asked for its window");
    window.set_size(PhysicalSize::new(width, height));
    component.show().expect("nothing to fail without a screen");
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    window
}

/// The sizes of a phone or of a desktop, with no slides or fades: a
/// picture is of the end of them.
fn look(theme: &Theme<'_>, phone: bool) {
    theme.set_touch(phone);
    theme.set_motion(0.0);
}

/// The app's own title strip, as on Windows and Linux.
fn frame_of(logic: &WindowLogic<'_>) {
    logic.set_chrome(Chrome::Own);
    logic.set_minimize_name(i18n::t!("window-minimize").into());
    logic.set_maximize_name(i18n::t!("window-maximize").into());
    logic.set_restore_name(i18n::t!("window-restore").into());
    logic.set_close_name(i18n::t!("close").into());
}

/// The ids of the elements an item is drawn for, `Component::id`.
fn ids(item: &ItemRc) -> impl Iterator<Item = SharedString> + use<> {
    let count = item.element_count().unwrap_or(0);
    let mut ids = Vec::new();
    for element in 0..count {
        ids.extend(
            item.element_type_names_and_ids(element)
                .into_iter()
                .flatten()
                .map(|(_, id)| id)
                .filter(|id| !id.is_empty()),
        );
    }
    ids.into_iter()
}

fn id(item: &ItemRc) -> String {
    item.element_type_names_and_ids(0)
        .and_then(|names| names.into_iter().next())
        .map(|(kind, id)| if id.is_empty() { kind } else { id })
        .unwrap_or_default()
        .to_string()
}

fn label(item: &ItemRc) -> String {
    item.accessible_string_property(AccessibleStringProperty::Label)
        .unwrap_or_default()
        .to_string()
}

fn parent(item: &ItemRc) -> Option<ItemRc> {
    item.parent_item(ParentItemTraversalMode::StopAtPopups)
}

fn value(item: &ItemRc) -> String {
    [
        AccessibleStringProperty::Value,
        AccessibleStringProperty::Checked,
        AccessibleStringProperty::Expanded,
    ]
    .into_iter()
    .filter_map(|what| item.accessible_string_property(what))
    .map(|said| said.to_string())
    .collect::<Vec<_>>()
    .join(" ")
}

/// The role, the name and the value a screen reader gives an item: its
/// own, or those of the nearest control around it.
fn spoken(item: &ItemRc) -> (AccessibleRole, String, String) {
    let mut at = Some(item.clone());
    while let Some(item) = at {
        let role = item.accessible_role();
        if role != AccessibleRole::None {
            return (role, label(&item), value(&item));
        }
        at = parent(&item);
    }
    (AccessibleRole::None, String::new(), String::new())
}

/// The part of an item that can be seen or scrolled to; `None` when
/// something hides it.
fn reachable(item: &ItemRc) -> Option<Area> {
    let mut area = Area::of(item);
    // What the clips further out cut: the item, or the view it scrolls
    // in.
    let mut seen = area;
    let mut scrolls = false;
    let mut at = parent(item);
    while let Some(around) = at {
        if around.downcast::<Flickable>().is_some() {
            seen = Area::of(&around);
            scrolls = true;
        } else if let Some(clip) = around.downcast::<Clip>() {
            if clip.as_pin_ref().clip() {
                if clip.as_pin_ref().is_visibility_clip() {
                    return None;
                }
                seen = seen.within(Area::of(&around));
                if !scrolls {
                    area = area.within(seen);
                }
            }
        }
        if seen.is_empty() || area.is_empty() {
            return None;
        }
        at = parent(&around);
    }
    let size = item.window_adapter()?.window().size();
    let window = Area {
        x: 0.0,
        y: 0.0,
        width: size.width as f32,
        height: size.height as f32,
    };
    (!seen.within(window).is_empty()).then_some(area)
}
