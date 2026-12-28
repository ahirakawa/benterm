//! The panes of a window: a tree of splits with a terminal or a browser
//! in each pane.
//!
//! The tree decides where every pane goes. The grid element lays the panes
//! out against the bounds it is given in the same frame, so a terminal is
//! never sized for the window's previous size.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use benterm_layout::{
    Direction, LayoutError, PaneBorder, PaneId, PanePlace, PaneTree, Size as TabSize,
    SplitDirection, TreeShape,
};
use benterm_terminal::{FinishedCommand, Notification, WindowSize};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, AnyView, App, AppContext, AvailableSpace, BorderStyle, Bounds, ContentMask,
    Context, Corners, CursorStyle, DispatchPhase, DragMoveEvent, Edges, Element, ElementId, Entity,
    EntityId, EventEmitter, FocusHandle, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, InteractiveElement, IntoElement, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render,
    SharedString, StatefulInteractiveElement, Style, Styled, Subscription, Window, actions, div,
    fill, outline, point, px, relative, size,
};

use crate::browser::{BrowserError, BrowserEvent, BrowserView, OpenBrowser};
use crate::design::{PANE_DROP_ALPHA, PANE_GAP};
use crate::icons;
use crate::program_icon::ProgramIcon;
use crate::terminal_view::{StartedTerminal, TerminalEvent, TerminalView, hsla};
use crate::theme::{
    PaneTheme, ProgramColors, RADIUS_CARD, RADIUS_CONTROL, TerminalTheme, Theme, small_text,
};
use crate::tooltip::Tooltip;

actions!(
    pane,
    [
        /// Splits the focused pane and starts a shell on the right.
        SplitRight,
        /// Splits the focused pane and starts a shell below.
        SplitDown,
        FocusLeft,
        FocusRight,
        FocusUp,
        FocusDown,
        ResizeLeft,
        ResizeRight,
        ResizeUp,
        ResizeDown,
        ToggleZoom,
        /// Gives the panes of the tab equal sizes.
        EqualizePanes,
    ]
);

/// The key context of the grid, which its bindings are limited to.
const KEY_CONTEXT: &str = "PaneGrid";

/// How far a keyboard resize moves a split border, in pixels.
const RESIZE_STEP: i32 = 40;

/// Binds the pane keys, which follow Ghostty's macOS defaults.
pub fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("cmd-d", SplitRight, context),
        KeyBinding::new("cmd-shift-d", SplitDown, context),
        KeyBinding::new("cmd-alt-left", FocusLeft, context),
        KeyBinding::new("cmd-alt-right", FocusRight, context),
        KeyBinding::new("cmd-alt-up", FocusUp, context),
        KeyBinding::new("cmd-alt-down", FocusDown, context),
        KeyBinding::new("ctrl-cmd-left", ResizeLeft, context),
        KeyBinding::new("ctrl-cmd-right", ResizeRight, context),
        KeyBinding::new("ctrl-cmd-up", ResizeUp, context),
        KeyBinding::new("ctrl-cmd-down", ResizeDown, context),
        KeyBinding::new("cmd-shift-enter", ToggleZoom, context),
        KeyBinding::new("ctrl-cmd-=", EqualizePanes, context),
        // Not a key of Ghostty, which has no browser: the key that moves
        // to the address, with shift.
        KeyBinding::new("cmd-shift-l", OpenBrowser, context),
    ]);
}

/// No pane is made smaller than this, in pixels: a few cells inside the
/// terminal's padding, inside the frame and below the header.
const MIN_PANE: TabSize = TabSize::new(88, 88);

/// How thick the drawn lines are.
const LINE: Pixels = px(1.);

/// How far on each side of a border the mouse can grab it: the whole gap
/// between the frames of the panes beside it.
pub(crate) const GRAB: Pixels = px(PANE_GAP / 2.);

/// The corners of the frame of a pane.
const RADIUS: Pixels = px(RADIUS_CARD);

/// Starts the terminal of a new pane, given the id the pane has in its
/// tree, so the program can be told which pane it runs in, the directory
/// to start in if there is one, and the size the terminal starts with.
/// Shared by the panes of every tab.
pub type SpawnTerminal =
    Rc<dyn Fn(PaneId, &TerminalTheme, Option<&Path>, WindowSize) -> io::Result<StartedTerminal>>;

/// Starts the terminal of `pane` in `directory`. If none starts there, as
/// when the directory has just been removed or may not be entered, starts
/// one where `spawn` puts a terminal that is given no directory.
pub(crate) fn spawn_in(
    spawn: &SpawnTerminal,
    pane: PaneId,
    theme: &TerminalTheme,
    directory: Option<&Path>,
    size: WindowSize,
) -> io::Result<StartedTerminal> {
    match spawn(pane, theme, directory, size) {
        Err(_) if directory.is_some() => spawn(pane, theme, None, size),
        result => result,
    }
}

/// The first pane of a new tab: its tree and the terminal started for it.
///
/// The tree comes first, because it gives the pane its id and the
/// terminal is started with that id. Both exist before the grid does, so
/// a program that fails to start is reported without a tab, or a window,
/// having been opened for it.
pub struct FirstPane {
    tree: PaneTree,
    started: StartedTerminal,
}

impl FirstPane {
    /// Makes the tree and starts the terminal of its pane with `spawn`,
    /// in `directory` if there is one and a terminal starts there. The
    /// terminal starts with `size`, which a window that has been drawn
    /// knows for its pane area; without one it starts with the usual 24
    /// rows and 80 columns and is fitted when it is first drawn.
    pub fn start(
        spawn: &SpawnTerminal,
        theme: &TerminalTheme,
        directory: Option<&Path>,
        size: Option<WindowSize>,
    ) -> io::Result<Self> {
        let size = size.unwrap_or_default();
        Self::start_with(|pane| spawn_in(spawn, pane, theme, directory, size))
    }

    /// Makes the tree and starts the terminal of its pane with `start`,
    /// which is given the pane's id.
    pub fn start_with(
        start: impl FnOnce(PaneId) -> io::Result<StartedTerminal>,
    ) -> io::Result<Self> {
        let tree = PaneTree::new(MIN_PANE);
        let started = start(tree.focused())?;
        Ok(Self { tree, started })
    }

    pub fn id(&self) -> PaneId {
        self.tree.focused()
    }
}

/// A terminal that has the id of a pane and is in no grid: it runs behind
/// the window until a tab is opened for it. It keeps the tree that gave
/// it its id, which becomes the tree of that tab, so the id the program
/// was told stays the id of its pane.
pub(crate) struct LoneTerminal {
    tree: PaneTree,
    view: Entity<TerminalView>,
}

impl LoneTerminal {
    pub(crate) fn id(&self) -> PaneId {
        self.tree.focused()
    }

    pub(crate) fn view(&self) -> &Entity<TerminalView> {
        &self.view
    }
}

impl FirstPane {
    /// Makes the view of the terminal without a grid to hold it.
    pub(crate) fn into_lone<V: 'static>(
        self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> LoneTerminal {
        let Self { tree, started } = self;
        let view = cx.new(|cx| TerminalView::new(started, theme, window, cx));
        LoneTerminal { tree, view }
    }
}

/// What a pane of a saved session held.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SavedPane {
    /// A shell, in the directory if there is one.
    Terminal(Option<PathBuf>),
    /// A browser at the address, or one that shows no page.
    Browser(Option<String>),
}

/// What a pane made again starts with.
pub(crate) enum StartedPane {
    Terminal(Box<StartedTerminal>),
    /// The address of the page. The page itself is made with the grid,
    /// as it needs the window.
    Browser(Option<String>),
}

/// The panes of a tab made again from a saved session: the tree, and the
/// terminal started for each of its panes that has one.
///
/// As with [`FirstPane`], the tree comes first and gives every pane its
/// id, and all terminals have started before a grid is made for them.
pub struct RestoredPanes {
    tree: PaneTree,
    started: Vec<(PaneId, StartedPane)>,
}

impl RestoredPanes {
    /// Makes a tree with the splits of `shape` and starts a terminal for
    /// each pane that had one with `spawn`, in the pane's directory if it
    /// has one and a terminal starts there. `focused` counts the panes
    /// from 0 in tree order. If a terminal does not start, the ones
    /// started are dropped.
    pub fn start(
        shape: TreeShape<SavedPane>,
        focused: usize,
        spawn: &SpawnTerminal,
        theme: &TerminalTheme,
    ) -> io::Result<Self> {
        Self::start_with(shape, focused, |id, saved| match saved {
            SavedPane::Terminal(directory) => {
                let started = spawn_in(
                    spawn,
                    id,
                    theme,
                    directory.as_deref(),
                    WindowSize::default(),
                )?;
                Ok(StartedPane::Terminal(Box::new(started)))
            }
            SavedPane::Browser(url) => Ok(StartedPane::Browser(url)),
        })
    }

    pub(crate) fn start_with<T>(
        shape: TreeShape<T>,
        focused: usize,
        mut start: impl FnMut(PaneId, T) -> io::Result<StartedPane>,
    ) -> io::Result<Self> {
        let (tree, panes) = PaneTree::from_shape(shape, focused, MIN_PANE);
        let started = panes
            .into_iter()
            .map(|(id, saved)| start(id, saved).map(|pane| (id, pane)))
            .collect::<io::Result<_>>()?;
        Ok(Self { tree, started })
    }

    /// The id of the pane at place `index`, counted from 0 in tree
    /// order.
    pub fn id(&self, index: usize) -> Option<PaneId> {
        self.started.get(index).map(|(id, _)| *id)
    }

    /// Makes the pane at place `index` show `history` above the output
    /// of its program. See [`StartedTerminal::show_before`].
    pub fn show_before(&mut self, index: usize, history: Vec<u8>) {
        if let Some((_, StartedPane::Terminal(started))) = self.started.get_mut(index) {
            started.show_before(history);
        }
    }

    /// Makes the pane at place `index` type `command` into its shell
    /// once it shows what it showed before. See
    /// [`StartedTerminal::type_first`].
    pub fn type_first(&mut self, index: usize, command: String) {
        if let Some((_, StartedPane::Terminal(started))) = self.started.get_mut(index) {
            started.type_first(command);
        }
    }
}

/// Why a pane was not split.
#[derive(Debug)]
pub(crate) enum SplitError {
    /// The tree refused: the tab is too small for another pane.
    Layout(LayoutError),
    /// The terminal of the new pane did not start.
    Spawn(io::Error),
}

/// What a grid tells the tab it is in.
#[derive(Clone, Debug, PartialEq)]
pub enum PaneGridEvent {
    /// The focused pane, or its title, changed.
    TitleChanged,
    /// The program of a pane asked for a notification.
    Notified(PaneId, Notification),
    /// A command that was no agent's finished in the pane.
    CommandFinished(PaneId, FinishedCommand),
    /// The last pane was closed, so the tab has nothing left to show. The
    /// grid still holds that pane until the grid is dropped. `keep` is
    /// whether the user closed it, so that it can be opened again.
    Emptied { keep: bool },
    /// The user closed a pane that was not the last, which was at the
    /// place. The grid holds what it showed for
    /// [`PaneGrid::take_closed`] to take, in the same update.
    PaneClosed(PaneId, PanePlace),
    /// A right click on a pane asked for its menu at this point in the
    /// window.
    MenuRequested(PaneId, Point<Pixels>),
    /// A command-click on a web address in the terminal of a pane. The
    /// window decides where it opens: the terminal may be in the peek.
    OpenUrl(PaneId, String),
    /// A command-click on an existing file or folder path in the terminal
    /// of a pane.
    OpenPath(PaneId, PathBuf),
    /// A pane's program exited with a non-zero status shortly after
    /// starting (or with 127, command not found), right before the pane
    /// closes.
    StartupFailed(PaneId, crate::toast::StartupFailure),
}

/// What the header of a pane says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneHeader {
    /// The program in front of the terminal, or `browser`.
    pub name: String,
    /// The directory of that program, with the home directory as `~`, or
    /// the page of the browser.
    pub detail: Option<String>,
}

/// Where the parts of a pane are drawn, in window coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PaneParts {
    /// The rounded frame around the pane.
    pub(crate) frame: Bounds<Pixels>,
    /// The header row at the top of the frame, when panes have one.
    pub(crate) header: Option<Bounds<Pixels>>,
    /// Where the terminal or the browser of the pane is drawn.
    pub(crate) content: Bounds<Pixels>,
}

/// Where the parts of a pane go in `place`, the place the tree gives it,
/// with a header `header` high if panes have one.
///
/// The frame leaves half the gap to each side. The content is inside the
/// frame's line, and as far from the frame's top and bottom as its
/// corners are round: a terminal paints its background to the corners of
/// its place, which would show outside a round corner. The grid paints
/// the frame's background there instead. With a header, the header has
/// the round corners at the top.
pub(crate) fn pane_place(place: Bounds<Pixels>, header: Option<Pixels>) -> PaneParts {
    let frame = Bounds::from_corners(
        place.origin + point(GRAB, GRAB),
        place.bottom_right() - point(GRAB, GRAB),
    );
    let header = header.map(|height| {
        Bounds::new(
            frame.origin,
            size(frame.size.width, height.min(frame.size.height)),
        )
    });
    let top = header.map_or(frame.top() + RADIUS, |header| header.bottom());
    let bottom = (frame.bottom() - RADIUS).max(top);
    let content = Bounds::from_corners(
        point(frame.left() + LINE, top),
        point((frame.right() - LINE).max(frame.left() + LINE), bottom),
    );
    PaneParts {
        frame,
        header,
        content,
    }
}

/// How high the header of a pane drawn with `theme` is, `None` when panes
/// have no header.
fn header_height(theme: &PaneTheme) -> Option<Pixels> {
    theme
        .header
        .then(|| px(crate::design::pane_header_height(theme.font_size)))
}

/// `text` as the header of a pane shows it: each control character, such
/// as a newline or an escape a directory or a page title may hold, as a
/// space. The header has room for one line, and shows what is named on
/// the terminal's side as text.
pub(crate) fn header_text(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// What a directory is shown by in the header of a pane: the path, with
/// the home directory `home` as `~`.
pub(crate) fn header_directory(directory: &Path, home: Option<&Path>) -> String {
    let shown = match home.and_then(|home| directory.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => directory.display().to_string(),
    };
    header_text(&shown)
}

/// The last part of `directory`, or `~` for the home directory, as a
/// tab names the folder of a shell.
fn folder_name(directory: &Path, home: Option<&Path>) -> String {
    if home == Some(directory) {
        return "~".to_owned();
    }
    let name = directory.file_name().map_or_else(
        || directory.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    header_text(&name)
}

/// What a pane shows.
#[derive(Clone)]
pub(crate) enum Content {
    Terminal(Entity<TerminalView>),
    Browser(Entity<BrowserView>),
}

struct Pane {
    content: Content,
    _events: Subscription,
}

impl Pane {
    fn terminal(&self) -> Option<&Entity<TerminalView>> {
        match &self.content {
            Content::Terminal(view) => Some(view),
            Content::Browser(_) => None,
        }
    }

    fn browser(&self) -> Option<&Entity<BrowserView>> {
        match &self.content {
            Content::Terminal(_) => None,
            Content::Browser(view) => Some(view),
        }
    }

    /// The handle GPUI's focus is on while the pane has the keyboard.
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.content {
            Content::Terminal(view) => view.read(cx).focus_handle().clone(),
            Content::Browser(view) => view.read(cx).focus_handle().clone(),
        }
    }

    fn view(&self) -> AnyView {
        match &self.content {
            Content::Terminal(view) => view.clone().into(),
            Content::Browser(view) => view.clone().into(),
        }
    }
}

/// The panes of a window and the terminals and browsers in them.
pub struct PaneGrid {
    tree: PaneTree,
    panes: HashMap<PaneId, Pane>,
    /// The pane that is drawn elsewhere, by the peek, while it is.
    hidden: Option<PaneId>,
    spawn: SpawnTerminal,
    theme: Theme,
    /// Where the grid was laid out in the last frame, in window
    /// coordinates.
    bounds: Bounds<Pixels>,
    /// The border being dragged, named by the pane and side that move it.
    drag: Option<(PaneId, Direction)>,
    /// Where the pane dragged by its header goes if it is let go now.
    drop: Option<(PaneId, Direction)>,
    /// The panes that need the user, outlined in the attention color.
    marked: HashSet<PaneId>,
    /// What the panes the user closed showed, until the window takes it.
    closed: Vec<(PaneId, Content)>,
}

impl PaneGrid {
    /// A grid with the one pane `first`. `spawn` starts the terminal of
    /// every pane split off later.
    pub fn new(
        first: FirstPane,
        spawn: SpawnTerminal,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let FirstPane { tree, started } = first;
        let mut grid = Self {
            tree,
            panes: HashMap::new(),
            hidden: None,
            spawn,
            theme,
            bounds: Bounds::default(),
            drag: None,
            drop: None,
            marked: HashSet::new(),
            closed: Vec::new(),
        };
        grid.add_pane(grid.tree.focused(), started, window, cx);
        grid
    }

    /// A grid with the one pane of `lone`, a terminal that has been
    /// running behind the window. The terminal is the same one: its
    /// program, its screen and its id stay.
    pub(crate) fn adopting(
        lone: LoneTerminal,
        spawn: SpawnTerminal,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let LoneTerminal { tree, view } = lone;
        let id = tree.focused();
        // The theme may have changed while nothing drew the terminal.
        view.update(cx, |terminal, cx| terminal.set_theme(theme.clone(), cx));
        let events = cx.subscribe_in(&view, window, move |this, _, event, window, cx| {
            this.on_terminal_event(id, event.clone(), window, cx);
        });
        let panes = HashMap::from([(
            id,
            Pane {
                content: Content::Terminal(view),
                _events: events,
            },
        )]);
        Self {
            tree,
            panes,
            hidden: None,
            spawn,
            theme,
            bounds: Bounds::default(),
            drag: None,
            drop: None,
            marked: HashSet::new(),
            closed: Vec::new(),
        }
    }

    /// Closes a pane whatever its program is doing, as the user does.
    /// Leaves `pane` out of what the grid draws, for the peek that draws
    /// it, or draws every pane again.
    pub(crate) fn set_hidden(&mut self, pane: Option<PaneId>, cx: &mut Context<Self>) {
        if self.hidden != pane {
            self.hidden = pane;
            cx.notify();
        }
    }

    pub(crate) fn close_pane(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        self.close(id, true, window, cx);
    }

    /// Takes what the pane `id`, which the user closed, showed. Dropped
    /// in the update that takes it, it ends the pane's program.
    pub(crate) fn take_closed(&mut self, id: PaneId) -> Option<Content> {
        let at = self.closed.iter().position(|(pane, _)| *pane == id)?;
        Some(self.closed.remove(at).1)
    }

    /// Closes a pane as [`close_pane`](Self::close_pane) does, for a
    /// program that ends it, and does not keep it to open again.
    pub(crate) fn end_pane(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        self.close(id, false, window, cx);
    }

    /// A grid with the one pane `id`, which shows `content`: a pane
    /// moved here from the grid of another tab, with its id, its view and
    /// what runs in it.
    pub(crate) fn holding(
        id: PaneId,
        content: Content,
        spawn: SpawnTerminal,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut grid = Self {
            tree: PaneTree::with_pane(id, MIN_PANE),
            panes: HashMap::new(),
            hidden: None,
            spawn,
            theme,
            bounds: Bounds::default(),
            drag: None,
            drop: None,
            marked: HashSet::new(),
            closed: Vec::new(),
        };
        grid.hold(id, content, window, cx);
        grid
    }

    /// What pane `id` shows, to move it to another grid.
    pub(crate) fn content(&self, id: PaneId) -> Option<Content> {
        self.panes.get(&id).map(|pane| pane.content.clone())
    }

    /// Takes in pane `id`, which shows `content`, from the grid of another
    /// tab: it splits the focused pane, on the right, and becomes the
    /// focused pane. It is marked as needing the user with `marked`.
    /// The keyboard is left where it is. A tab too small for another
    /// pane is left as it is.
    pub(crate) fn take_in(
        &mut self,
        id: PaneId,
        content: Content,
        marked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), LayoutError> {
        self.go_by(crate::pane_area::pane_area(window, cx).unwrap_or_default());
        let tab = self.tab_size();
        let focused = self.tree.focused();
        self.tree.insert(id, focused, SplitDirection::Right, tab)?;
        self.hold(id, content, window, cx);
        if marked {
            self.marked.insert(id);
        }
        self.fit_panes(cx);
        cx.emit(PaneGridEvent::TitleChanged);
        cx.notify();
        Ok(())
    }

    /// Lets go of pane `id`, which another grid has taken in, without
    /// ending what runs in it. The pane beside it takes its space, as at
    /// a close. The last pane is not let go: its tab closes instead.
    pub(crate) fn let_go(&mut self, id: PaneId, cx: &mut Context<Self>) {
        let was_focused = self.tree.focused() == id;
        if self.tree.close(id, self.tab_size()).is_err() {
            return;
        }
        self.panes.remove(&id);
        self.marked.remove(&id);
        if self.hidden == Some(id) {
            self.hidden = None;
        }
        if self.drag.is_some_and(|(pane, _)| pane == id) {
            self.drag = None;
        }
        self.fit_panes(cx);
        if was_focused {
            cx.emit(PaneGridEvent::TitleChanged);
        }
        cx.notify();
    }

    /// Whether the keyboard is in pane `id`.
    pub(crate) fn pane_has_focus(&self, id: PaneId, window: &Window, cx: &App) -> bool {
        self.panes
            .get(&id)
            .is_some_and(|pane| pane.focus_handle(cx).contains_focused(window, cx))
    }

    /// Whether pane `id` is left out of what the grid draws, because the
    /// peek draws it.
    pub(crate) fn is_hidden(&self, id: PaneId) -> bool {
        self.hidden == Some(id)
    }

    /// Keeps `content` as what pane `id` shows, and follows its events.
    fn hold(&mut self, id: PaneId, content: Content, window: &mut Window, cx: &mut Context<Self>) {
        let events = match &content {
            Content::Terminal(view) => {
                cx.subscribe_in(view, window, move |this, _, event, window, cx| {
                    this.on_terminal_event(id, event.clone(), window, cx);
                })
            }
            Content::Browser(view) => {
                cx.subscribe_in(view, window, move |this, _, event, window, cx| {
                    this.on_browser_event(id, *event, window, cx);
                })
            }
        };
        self.panes.insert(
            id,
            Pane {
                content,
                _events: events,
            },
        );
    }

    /// A grid with the splits and the terminals of `panes`. `spawn`
    /// starts the terminal of every pane split off later.
    pub fn restored(
        panes: RestoredPanes,
        spawn: SpawnTerminal,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let RestoredPanes { tree, started } = panes;
        let mut grid = Self {
            tree,
            panes: HashMap::new(),
            hidden: None,
            spawn,
            theme,
            bounds: Bounds::default(),
            drag: None,
            drop: None,
            marked: HashSet::new(),
            closed: Vec::new(),
        };
        for (id, started) in started {
            match started {
                StartedPane::Terminal(started) => grid.add_pane(id, *started, window, cx),
                StartedPane::Browser(url) => grid.add_browser(id, url.as_deref(), window, cx),
            }
        }
        grid
    }

    /// The splits of the grid and their ratios, with the id of each pane.
    pub fn shape(&self) -> TreeShape<PaneId> {
        self.tree.shape()
    }

    /// The panes, from top left to bottom right in tree order.
    pub fn panes(&self) -> Vec<PaneId> {
        self.tree.panes()
    }

    pub fn focused(&self) -> PaneId {
        self.tree.focused()
    }

    /// The pane currently zoomed to fill the tab, if any.
    pub fn zoomed(&self) -> Option<PaneId> {
        self.tree.zoomed()
    }

    /// The names of the panes hidden by the zoomed pane, in the order of
    /// [`panes`](Self::panes); none while no pane is zoomed.
    pub fn hidden_by_zoom(&self, cx: &App) -> Vec<String> {
        let Some(zoomed) = self.tree.zoomed() else {
            return Vec::new();
        };
        self.tree
            .panes()
            .into_iter()
            .filter(|id| *id != zoomed)
            .map(|id| {
                self.short_name(id, cx)
                    .unwrap_or_else(|| crate::tab_group::UNTITLED.to_owned())
            })
            .collect()
    }

    /// A short name for pane `id`: the program in front, or the folder it
    /// is in when that program is a shell; `browser` for a browser. A
    /// terminal whose program in front has not been read yet has none.
    pub fn short_name(&self, id: PaneId, cx: &App) -> Option<String> {
        let view = match &self.panes.get(&id)?.content {
            Content::Terminal(view) => view.read(cx),
            Content::Browser(_) => return Some("browser".to_owned()),
        };
        let program = view.program_in_front()?;
        match view.directory_in_front() {
            Some(directory) if crate::program_icon::is_shell(program) => {
                let home = std::env::var_os("HOME").map(PathBuf::from);
                Some(folder_name(directory, home.as_deref()))
            }
            _ => Some(program.to_owned()),
        }
    }

    /// The pane and the side of it that a pane dragged by its header
    /// goes to if it is let go now, shown on the screen.
    pub fn drop_target(&self) -> Option<(PaneId, Direction)> {
        self.drop
    }

    pub fn needs_attention(&self, id: PaneId) -> bool {
        self.marked.contains(&id)
    }

    /// Whether any pane of the grid needs the user.
    pub fn has_attention(&self) -> bool {
        !self.marked.is_empty()
    }

    /// Marks the panes of the grid that are among `marked`, and only
    /// those.
    pub(crate) fn set_attention(&mut self, marked: &HashSet<PaneId>, cx: &mut Context<Self>) {
        let mine: HashSet<PaneId> = self
            .panes
            .keys()
            .filter(|id| marked.contains(id))
            .copied()
            .collect();
        if mine != self.marked {
            self.marked = mine;
            cx.notify();
        }
    }

    pub fn terminal(&self, id: PaneId) -> Option<&Entity<TerminalView>> {
        self.panes.get(&id).and_then(Pane::terminal)
    }

    pub fn browser(&self, id: PaneId) -> Option<&Entity<BrowserView>> {
        self.panes.get(&id).and_then(Pane::browser)
    }

    /// Where the terminal or the browser of each pane was put in the last
    /// frame, in window coordinates, in the order of [`panes`](Self::panes):
    /// inside its frame and below its header.
    pub fn pane_bounds(&self) -> Vec<(PaneId, Bounds<Pixels>)> {
        self.places()
            .into_iter()
            .map(|(id, place)| (id, place.content))
            .collect()
    }

    fn places(&self) -> Vec<(PaneId, PaneParts)> {
        pane_places(&self.tree, self.bounds, header_height(&self.theme.panes))
    }

    /// Where the frame of each pane was drawn in the last frame, in window
    /// coordinates, in the order of [`panes`](Self::panes). The frames
    /// are [`PANE_GAP`](crate::design::PANE_GAP) apart.
    pub fn pane_frames(&self) -> Vec<(PaneId, Bounds<Pixels>)> {
        self.places()
            .into_iter()
            .map(|(id, place)| (id, place.frame))
            .collect()
    }

    /// The panes drawn dimmed, in the order of [`panes`](Self::panes):
    /// every pane on view but the focused one, when more than one is on
    /// view and the theme dims at all. A pane the peek shows is not on
    /// view here, and nor are the others while one is zoomed.
    pub fn dimmed_panes(&self) -> Vec<PaneId> {
        if self.theme.panes.unfocused_dim <= 0. {
            return Vec::new();
        }
        let shown: Vec<_> = match self.tree.zoomed() {
            Some(zoomed) => vec![zoomed],
            None => self.tree.panes(),
        }
        .into_iter()
        .filter(|id| Some(*id) != self.hidden)
        .collect();
        if shown.len() < 2 {
            return Vec::new();
        }
        let focused = self.tree.focused();
        shown.into_iter().filter(|id| *id != focused).collect()
    }

    /// The icon of the program in front of pane `id`; a browser has the
    /// icon of any other program.
    pub fn program_icon(&self, id: PaneId, cx: &App) -> Option<ProgramIcon> {
        Some(match &self.panes.get(&id)?.content {
            Content::Terminal(view) => {
                let view = view.read(cx);
                ProgramIcon::of(view.agent_status().agent, view.program_in_front())
            }
            Content::Browser(_) => ProgramIcon::Other,
        })
    }

    /// The name and the character of the bot whose agent is in pane `id`.
    fn bot_face(&self, id: PaneId, cx: &App) -> Option<(String, benterm_characters::Character)> {
        match &self.panes.get(&id)?.content {
            Content::Terminal(view) => view.read(cx).bot_face.clone(),
            Content::Browser(_) => None,
        }
    }

    /// What the header of pane `id` says, whether or not headers are shown.
    /// A terminal whose program in front has not been read yet has none.
    pub fn header(&self, id: PaneId, cx: &App) -> Option<PaneHeader> {
        match &self.panes.get(&id)?.content {
            Content::Terminal(view) => {
                let view = view.read(cx);
                let home = std::env::var_os("HOME").map(PathBuf::from);
                Some(PaneHeader {
                    name: view.program_in_front()?.to_owned(),
                    detail: view
                        .directory_in_front()
                        .map(|directory| header_directory(directory, home.as_deref())),
                })
            }
            Content::Browser(view) => Some(PaneHeader {
                name: "browser".to_owned(),
                detail: Some(header_text(&view.read(cx).title())),
            }),
        }
    }

    /// The theme the grid draws its lines with and starts new panes with.
    pub fn theme(&self) -> &Theme {
        &self.theme
    }

    /// Draws every pane with `theme`, and starts new panes with it.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        for pane in self.panes.values() {
            let theme = theme.clone();
            match &pane.content {
                Content::Terminal(view) => {
                    view.update(cx, |terminal, cx| terminal.set_theme(theme, cx));
                }
                Content::Browser(view) => {
                    view.update(cx, |browser, cx| browser.set_theme(theme, cx));
                }
            }
        }
        self.theme = theme;
        cx.notify();
    }

    fn add_pane(
        &mut self,
        id: PaneId,
        started: StartedTerminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let theme = self.theme.clone();
        let view = cx.new(|cx| TerminalView::new(started, theme, window, cx));
        let events = cx.subscribe_in(&view, window, move |this, _, event, window, cx| {
            this.on_terminal_event(id, event.clone(), window, cx);
        });
        self.panes.insert(
            id,
            Pane {
                content: Content::Terminal(view),
                _events: events,
            },
        );
    }

    fn add_browser(
        &mut self,
        id: PaneId,
        url: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let initial_place = self
            .pane_bounds()
            .into_iter()
            .find(|(pane, _)| *pane == id)
            .and_then(|(_, pane)| crate::browser::initial_page_bounds(pane, &self.theme));
        let theme = self.theme.clone();
        let view = cx.new(|cx| BrowserView::new(url, theme, initial_place, window, cx));
        let events = cx.subscribe_in(&view, window, move |this, _, event, window, cx| {
            this.on_browser_event(id, *event, window, cx);
        });
        self.panes.insert(
            id,
            Pane {
                content: Content::Browser(view),
                _events: events,
            },
        );
    }

    fn on_browser_event(
        &mut self,
        id: PaneId,
        event: BrowserEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            BrowserEvent::TitleChanged if id == self.tree.focused() => {
                cx.emit(PaneGridEvent::TitleChanged);
                cx.notify();
            }
            BrowserEvent::TitleChanged => {}
            // The page was clicked, which the window does not see.
            BrowserEvent::TookKeyboard => self.focus(id, window, cx),
            BrowserEvent::CloseRequested => self.close(id, true, window, cx),
        }
    }

    fn on_terminal_event(
        &mut self,
        id: PaneId,
        event: TerminalEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TerminalEvent::TitleChanged if id == self.tree.focused() => {
                cx.emit(PaneGridEvent::TitleChanged);
                cx.notify();
            }
            TerminalEvent::TitleChanged => {}
            TerminalEvent::Notified(notification) => {
                cx.emit(PaneGridEvent::Notified(id, notification));
            }
            TerminalEvent::Exited => {
                let failure = self.terminal(id).and_then(|view| {
                    view.read(cx)
                        .startup_failure(cx.background_executor().now())
                });
                if let Some(failure) = failure {
                    cx.emit(PaneGridEvent::StartupFailed(id, failure));
                }
                self.close(id, false, window, cx);
            }
            // An agent's end is told by the agent's own news.
            TerminalEvent::CommandFinished { command, agent } => {
                if !agent {
                    cx.emit(PaneGridEvent::CommandFinished(id, command));
                }
            }
            TerminalEvent::GaveWayToShell => {}
            TerminalEvent::OpenUrl(url) => cx.emit(PaneGridEvent::OpenUrl(id, url)),
            TerminalEvent::OpenPath(path) => cx.emit(PaneGridEvent::OpenPath(id, path)),
            TerminalEvent::MenuRequested(position) => {
                cx.emit(PaneGridEvent::MenuRequested(id, position));
            }
        }
    }

    /// Opens the page at `url` in the browser pane at the right of pane
    /// `id`, or in a new one split off there. The keyboard stays where it
    /// is.
    pub(crate) fn open_link(
        &mut self,
        id: PaneId,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let right = self.tree.neighbor(id, Direction::Right, self.tab_size());
        if let Some(browser) = right.and_then(|pane| self.browser(pane)).cloned() {
            // The address was checked to be a web page's when it was found.
            let _ = browser.update(cx, |browser, cx| browser.open(url, cx));
            return;
        }
        let shown = self.bounds;
        if let Err(error) =
            self.open_browser(id, SplitDirection::Right, Some(url), shown, window, cx)
        {
            eprintln!("benterm: could not open {url}: {error}");
        }
    }

    /// Where a terminal opened from the focused pane starts. See
    /// [`TerminalView::directory_for_new_terminal`].
    pub fn directory_for_new_terminal(&self, cx: &App) -> Option<PathBuf> {
        self.directory_of(self.tree.focused(), cx)
    }

    fn directory_of(&self, id: PaneId, cx: &App) -> Option<PathBuf> {
        self.terminal(id)
            .and_then(|view| view.read(cx).directory_for_new_terminal())
    }

    /// The title the program in the focused pane set, if it set one, or
    /// what the browser in it calls its page.
    pub fn title(&self, cx: &App) -> Option<String> {
        match &self.panes.get(&self.tree.focused())?.content {
            Content::Terminal(view) => view.read(cx).screen().title.clone(),
            Content::Browser(view) => Some(view.read(cx).title()),
        }
    }

    /// Moves the keyboard focus to the tree's focused pane.
    pub fn focus_terminal(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = self.panes.get(&self.tree.focused()) {
            let handle = pane.focus_handle(cx);
            window.focus(&handle, cx);
        }
        cx.emit(PaneGridEvent::TitleChanged);
        cx.notify();
    }

    /// Whether the keyboard focus is in one of the grid's panes.
    pub(crate) fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.panes
            .values()
            .any(|pane| pane.focus_handle(cx).contains_focused(window, cx))
    }

    /// Closes the focused pane and ends its program. Closing the last pane
    /// empties the grid.
    pub fn close_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(self.tree.focused(), true, window, cx);
    }

    /// Makes `id` the focused pane and gives it the keyboard.
    pub(crate) fn focus(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let was_zoomed = self.tree.zoomed().is_some();
        if self.tree.focus(id).is_ok() {
            if was_zoomed && self.tree.zoomed().is_none() {
                self.fit_panes(cx);
            }
            self.focus_terminal(window, cx);
        }
    }

    /// The size the tree lays the panes out in: the grid's last bounds in
    /// whole pixels.
    fn tab_size(&self) -> TabSize {
        tab_size(self.bounds)
    }

    fn split(&mut self, direction: SplitDirection, window: &mut Window, cx: &mut Context<Self>) {
        self.split_at(self.tree.focused(), direction, window, cx);
    }

    /// Splits `id` as [`SplitRight`] and [`SplitDown`] split the focused
    /// pane, and gives the keyboard to the new pane.
    pub(crate) fn split_at(
        &mut self,
        id: PaneId,
        direction: SplitDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.split_off(id, direction, window, cx) {
            Ok(_) => {}
            // A tab too small for another pane is left as it is.
            Err(SplitError::Layout(_)) => return,
            Err(SplitError::Spawn(error)) => {
                eprintln!("benterm: could not start a terminal for the new pane: {error}");
            }
        }
        self.focus_terminal(window, cx);
    }

    /// Splits a pane and starts a terminal in the new one, which the tree
    /// then has as its focused pane.
    fn split_off(
        &mut self,
        id: PaneId,
        direction: SplitDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<PaneId, SplitError> {
        let tab = self.tab_size();
        let new = self
            .tree
            .split(id, direction, tab)
            .map_err(SplitError::Layout)?;
        // The new pane starts where the pane it was split from is, at
        // the size of the place the tree has just given it.
        let directory = self.directory_of(id, cx);
        let theme = &self.theme.terminal;
        let size = self
            .pane_bounds()
            .into_iter()
            .find(|(pane, _)| *pane == new)
            .map(|(_, place)| TerminalView::size_in(place.size, theme, cx))
            .unwrap_or_default();
        match spawn_in(&self.spawn, new, theme, directory.as_deref(), size) {
            Ok(started) => {
                self.add_pane(new, started, window, cx);
                self.fit_panes(cx);
                Ok(new)
            }
            Err(error) => {
                // The pane that was split takes the space back and the
                // focus with it.
                let _ = self.tree.close(new, tab);
                Err(SplitError::Spawn(error))
            }
        }
    }

    /// Tells every terminal the size of the place its pane has now. A
    /// frame does the same for the grid on view; a grid that is not on
    /// view has no frame to wait for. A terminal that already has the
    /// size is left alone.
    fn fit_panes(&self, cx: &mut Context<Self>) {
        for (id, place) in self.pane_bounds() {
            if let Some(view) = self.terminal(id) {
                view.update(cx, |terminal, _| terminal.fit(place.size));
            }
        }
    }

    /// Lays the grid out in `area`, where the window shows its grids, if
    /// no frame and no split has laid it out yet, and tells its terminals
    /// their sizes. A grid that has a place keeps it until it is shown.
    pub(crate) fn lay_out_if_never_shown(&mut self, area: Bounds<Pixels>, cx: &mut Context<Self>) {
        if self.bounds.size.width <= px(0.) || self.bounds.size.height <= px(0.) {
            self.bounds = area;
            self.fit_panes(cx);
        }
    }

    /// Splits any pane of the grid for a caller outside the window, and
    /// returns the new pane. The focused pane and the keyboard stay where
    /// they are.
    ///
    /// `shown` is where the grid the window shows was laid out in the last
    /// frame. Every grid of a window is laid out in the same place, so
    /// the grid goes by it: a grid that is not on view was laid out for
    /// an older size of the window, or never. Its terminals are told
    /// their new sizes here, as no frame will.
    pub(crate) fn split_pane(
        &mut self,
        id: PaneId,
        direction: SplitDirection,
        shown: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<PaneId, SplitError> {
        self.go_by(shown);
        let focused = self.tree.focused();
        let split = self.split_off(id, direction, window, cx);
        let _ = self.tree.focus(focused);
        cx.notify();
        split
    }

    /// Splits pane `id` for a browser that shows the page at `url`, or
    /// no page without one, and returns the new pane. The focused pane
    /// and the keyboard stay where they are. `shown` is as for
    /// [`split_pane`](Self::split_pane).
    pub(crate) fn open_browser(
        &mut self,
        id: PaneId,
        direction: SplitDirection,
        url: Option<&str>,
        shown: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<PaneId, BrowserError> {
        if !self.panes.contains_key(&id) {
            return Err(BrowserError::UnknownPane);
        }
        self.go_by(shown);
        let focused = self.tree.focused();
        let tab = self.tab_size();
        let new = self
            .tree
            .split(id, direction, tab)
            .map_err(BrowserError::Layout)?;
        let _ = self.tree.focus(focused);
        self.add_browser(new, url, window, cx);
        self.fit_panes(cx);
        cx.notify();
        Ok(new)
    }

    /// Opens a browser pane at the right of the focused pane, as the
    /// user does, with the keyboard in its address. A tab too small for
    /// another pane is left as it is.
    fn open_browser_beside_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (focused, shown) = (self.tree.focused(), self.bounds);
        let opened = self.open_browser(focused, SplitDirection::Right, None, shown, window, cx);
        let Ok(new) = opened else {
            return;
        };
        let _ = self.tree.focus(new);
        if let Some(browser) = self.browser(new).cloned() {
            browser.update(cx, |browser, cx| browser.focus_address(window, cx));
        }
        cx.emit(PaneGridEvent::TitleChanged);
        cx.notify();
    }

    /// Opens a pane where a closed one was, with what `start` starts in
    /// it, and gives it the keyboard. `start` is given the id of the new
    /// pane and what starts the grid's terminals.
    pub(crate) fn reopen_pane(
        &mut self,
        place: &PanePlace,
        start: impl FnOnce(PaneId, &SpawnTerminal, &TerminalTheme) -> io::Result<StartedPane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<PaneId, SplitError> {
        self.go_by(crate::pane_area::pane_area(window, cx).unwrap_or_default());
        let tab = self.tab_size();
        let new = self.tree.reopen(place, tab).map_err(SplitError::Layout)?;
        match start(new, &self.spawn, &self.theme.terminal) {
            Ok(StartedPane::Terminal(started)) => self.add_pane(new, *started, window, cx),
            Ok(StartedPane::Browser(url)) => self.add_browser(new, url.as_deref(), window, cx),
            Err(error) => {
                let _ = self.tree.close(new, tab);
                return Err(SplitError::Spawn(error));
            }
        }
        self.fit_panes(cx);
        self.focus_terminal(window, cx);
        Ok(new)
    }

    /// Lays the grid out where the window shows its grids, `shown`, as of
    /// the last frame, before the grid changes its panes. Without a frame
    /// the grid keeps the place it has.
    fn go_by(&mut self, shown: Bounds<Pixels>) {
        if shown.size.width > px(0.) && shown.size.height > px(0.) {
            self.bounds = shown;
        }
    }

    fn focus_neighbor(
        &mut self,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_zoomed = self.tree.zoomed().is_some();
        if self
            .tree
            .focus_neighbor(direction, self.tab_size())
            .is_some()
        {
            if was_zoomed {
                self.fit_panes(cx);
            }
            self.focus_terminal(window, cx);
        }
    }

    fn resize_focused(&mut self, direction: Direction, cx: &mut Context<Self>) {
        if self.tree.zoomed().is_some() {
            return;
        }
        let tab = self.tab_size();
        if self
            .tree
            .resize_towards(self.tree.focused(), direction, RESIZE_STEP, tab)
            .is_ok()
        {
            self.fit_panes(cx);
            cx.notify();
        }
    }

    fn toggle_zoom(&mut self, cx: &mut Context<Self>) {
        let before = self.tree.zoomed();
        self.tree.toggle_zoom();
        if self.tree.zoomed() != before {
            self.drag = None;
            self.fit_panes(cx);
            cx.notify();
        }
    }

    /// Gives the panes equal sizes. While a pane is zoomed, the splits
    /// it hides are evened for when it is unzoomed.
    fn equalize(&mut self, cx: &mut Context<Self>) {
        self.tree.equalize();
        self.fit_panes(cx);
        cx.notify();
    }

    /// Closes a pane. The last pane is not taken out; the grid tells its
    /// tab that it is empty instead.
    ///
    /// The panes left are laid out as a split lays them out: where the
    /// window shows its grids now, and their terminals are told their new
    /// sizes, as no frame will for a grid that is not on view.
    ///
    /// With `keep`, as when the user closes the pane, the grid tells its
    /// tab what the pane was, to open it again.
    fn close(&mut self, id: PaneId, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.tree.panes() == [id] {
            cx.emit(PaneGridEvent::Emptied { keep });
            return;
        }
        let was_focused = self.tree.focused() == id;
        // A grid in a tab that is not shown leaves the keyboard alone.
        let had_focus = self.has_focus(window, cx);
        self.go_by(crate::pane_area::pane_area(window, cx).unwrap_or_default());
        let Ok(place) = self.tree.close_with_place(id, self.tab_size()) else {
            return;
        };
        let closed = self.panes.remove(&id);
        if keep && let Some(closed) = closed {
            // Not in the event: an entity in an event is let go only
            // in the next update, and with it the program.
            self.closed.push((id, closed.content));
            cx.emit(PaneGridEvent::PaneClosed(id, place));
        }
        self.marked.remove(&id);
        self.fit_panes(cx);
        if self.drag.is_some_and(|(pane, _)| pane == id) {
            self.drag = None;
        }
        if was_focused && had_focus {
            self.focus_terminal(window, cx);
        } else if was_focused {
            cx.emit(PaneGridEvent::TitleChanged);
            cx.notify();
        } else {
            cx.notify();
        }
    }

    /// Moves the dragged border to `position`, in window coordinates.
    fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some((pane, side)) = self.drag else {
            return;
        };
        let tab = self.tab_size();
        let Some(border) = self
            .tree
            .borders(tab)
            .into_iter()
            .find(|border| border.pane == pane && border.side == side)
        else {
            self.drag = None;
            return;
        };
        let local = position - self.bounds.origin;
        let (raw, extent, current) = match side {
            Direction::Right => (
                f32::from(local.x),
                tab.width as f32,
                i64::from(border.line.x),
            ),
            _ => (
                f32::from(local.y),
                tab.height as f32,
                i64::from(border.line.y),
            ),
        };
        let target = snap_position(raw, extent).round() as i64;
        let delta = (target - current).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        if delta != 0 && self.tree.resize(pane, side, delta, tab).is_ok() {
            cx.notify();
        }
    }

    /// Formats the split ratio badge while dragging a border (e.g. `"50% | 50%"`).
    fn drag_ratio_label(&self) -> Option<String> {
        let (pane, side) = self.drag?;
        let tab = self.tab_size();
        let border = self
            .tree
            .borders(tab)
            .into_iter()
            .find(|border| border.pane == pane && border.side == side)?;
        let (pos, extent) = match side {
            Direction::Right => (border.line.x as f32, tab.width as f32),
            _ => (border.line.y as f32, tab.height as f32),
        };
        if extent <= 0. {
            return None;
        }
        let first = ((pos / extent) * 100.).round().clamp(1., 99.) as u32;
        Some(format!("{first}% | {}%", 100 - first))
    }

    /// Where pane `dragged` goes if it is let go at `position`, in window
    /// coordinates: the pane whose frame is there, and the side of that
    /// frame nearest to `position`. Nowhere over the dragged pane itself,
    /// over a gap or outside the grid.
    fn drop_target_at(
        &self,
        dragged: PaneId,
        position: Point<Pixels>,
    ) -> Option<(PaneId, Direction)> {
        let (id, frame) = self
            .pane_frames()
            .into_iter()
            .filter(|(id, _)| Some(*id) != self.hidden)
            .find(|(_, frame)| frame.contains(&position))?;
        (id != dragged).then(|| (id, drop_side(frame, position)))
    }

    /// Shows where the pane of `dragged` goes if it is let go at
    /// `position`.
    fn drag_pane_over(
        &mut self,
        dragged: &DraggedPane,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let target = (dragged.grid == cx.entity_id())
            .then(|| self.drop_target_at(dragged.pane, position))
            .flatten();
        if target != self.drop {
            self.drop = target;
            cx.notify();
        }
    }

    /// Moves the pane of `dragged`, let go at `position`, to where it was
    /// shown to go, and gives it the keyboard.
    fn drop_pane(
        &mut self,
        dragged: &DraggedPane,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drop = None;
        cx.notify();
        if dragged.grid != cx.entity_id() {
            return;
        }
        let Some((target, side)) = self.drop_target_at(dragged.pane, position) else {
            return;
        };
        let tab = self.tab_size();
        if self.tree.move_pane(dragged.pane, target, side, tab).is_ok() {
            self.fit_panes(cx);
            self.focus_terminal(window, cx);
        }
    }
}

/// The side of `frame` nearest to `position`, measured as a share of the
/// frame's width or height so that a long pane has sides as easy to hit
/// as a wide one.
fn drop_side(frame: Bounds<Pixels>, position: Point<Pixels>) -> Direction {
    let share = |from: Pixels, length: Pixels| {
        if length > px(0.) {
            f32::from(from) / f32::from(length)
        } else {
            0.5
        }
    };
    let x = share(position.x - frame.left(), frame.size.width);
    let y = share(position.y - frame.top(), frame.size.height);
    [
        (x, Direction::Left),
        (1. - x, Direction::Right),
        (y, Direction::Up),
        (1. - y, Direction::Down),
    ]
    .into_iter()
    .min_by(|a, b| a.0.total_cmp(&b.0))
    .map_or(Direction::Left, |(_, side)| side)
}

/// The half of `frame` on `side`: where a pane dropped there goes.
fn drop_half(frame: Bounds<Pixels>, side: Direction) -> Bounds<Pixels> {
    let half = size(frame.size.width / 2., frame.size.height / 2.);
    match side {
        Direction::Left => Bounds::new(frame.origin, size(half.width, frame.size.height)),
        Direction::Right => Bounds::new(
            point(frame.left() + half.width, frame.top()),
            size(frame.size.width - half.width, frame.size.height),
        ),
        Direction::Up => Bounds::new(frame.origin, size(frame.size.width, half.height)),
        Direction::Down => Bounds::new(
            point(frame.left(), frame.top() + half.height),
            size(frame.size.width, frame.size.height - half.height),
        ),
    }
}

/// A pane being dragged by its header, and how it looks under the mouse:
/// the name its header shows.
#[derive(Clone)]
struct DraggedPane {
    /// The grid the pane is in. Only that grid takes it.
    grid: EntityId,
    pane: PaneId,
    label: String,
    theme: PaneTheme,
}

impl Render for DraggedPane {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        div()
            .flex()
            .items_center()
            .h(px(crate::design::pane_header_height(theme.font_size)))
            .px(px(10.))
            .rounded(px(RADIUS_CONTROL))
            .bg(hsla(theme.header_background))
            .border_1()
            .border_color(hsla(theme.focus_outline))
            .text_color(hsla(theme.header_text))
            .font_family(theme.font_family.clone())
            .text_size(px(small_text(theme.font_size)))
            .opacity(0.9)
            .child(self.label.clone())
    }
}

/// Snaps a dragged border position to 33%, 50%, or 67% of `extent` when within 8px.
fn snap_position(pos: f32, extent: f32) -> f32 {
    if extent <= 0. {
        return pos;
    }
    const SNAP_PX: f32 = 8.;
    for fraction in [1.0 / 3.0, 0.5, 2.0 / 3.0] {
        let anchor = extent * fraction;
        if (pos - anchor).abs() <= SNAP_PX {
            return anchor;
        }
    }
    pos
}

impl EventEmitter<PaneGridEvent> for PaneGrid {}

fn tab_size(bounds: Bounds<Pixels>) -> TabSize {
    let whole = |length: Pixels| f32::from(length).max(0.).floor() as u32;
    TabSize::new(whole(bounds.size.width), whole(bounds.size.height))
}

/// The place the tree gives each pane when the grid is laid out in
/// `bounds`, in whole pixels.
fn tree_places(tree: &PaneTree, bounds: Bounds<Pixels>) -> Vec<(PaneId, Bounds<Pixels>)> {
    tree.layout(tab_size(bounds))
        .into_iter()
        .map(|(id, rect)| {
            let origin = bounds.origin + point(px(rect.x as f32), px(rect.y as f32));
            (
                id,
                Bounds::new(origin, size(px(rect.width as f32), px(rect.height as f32))),
            )
        })
        .collect()
}

/// Where the parts of each pane go when the grid is laid out in `bounds`
/// with headers `header` high.
fn pane_places(
    tree: &PaneTree,
    bounds: Bounds<Pixels>,
    header: Option<Pixels>,
) -> Vec<(PaneId, PaneParts)> {
    tree_places(tree, bounds)
        .into_iter()
        .map(|(id, place)| (id, pane_place(place, header)))
        .collect()
}

/// Where a grid with one pane drawn with `theme` puts its terminal when
/// the grid is laid out in `area`: the place of the terminal of the first
/// pane of a tab, and of a terminal that has the pane area to itself. The
/// area goes through the tree as in a frame, which lays the panes out in
/// whole pixels.
pub(crate) fn lone_pane_bounds(area: Bounds<Pixels>, theme: &PaneTheme) -> Bounds<Pixels> {
    pane_places(&PaneTree::new(MIN_PANE), area, header_height(theme))
        .first()
        .map_or(area, |(_, place)| place.content)
}

/// How far the terminal of a pane that has the pane area to itself is
/// from each edge of the area, with panes drawn with `theme`. The peek
/// puts its terminal as far in, so that it has the size it has in such a
/// pane.
pub(crate) fn lone_pane_insets(theme: &PaneTheme) -> Edges<Pixels> {
    let area = Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(1000.)));
    let content = lone_pane_bounds(area, theme);
    Edges {
        top: content.top() - area.top(),
        right: area.right() - content.right(),
        bottom: area.bottom() - content.bottom(),
        left: content.left() - area.left(),
    }
}

/// The area that grabs a border: the gap between the frames beside it.
fn border_bounds(border: &PaneBorder, origin: Point<Pixels>) -> Bounds<Pixels> {
    let line = border.line;
    let start = origin + point(px(line.x as f32), px(line.y as f32));
    match border.side {
        Direction::Right => Bounds::new(
            start - point(GRAB, px(0.)),
            size(GRAB * 2., px(line.height as f32)),
        ),
        _ => Bounds::new(
            start - point(px(0.), GRAB),
            size(px(line.width as f32), GRAB * 2.),
        ),
    }
}

/// A button in the header of a pane.
#[derive(Clone, Copy)]
enum HeaderButton {
    SplitRight,
    SplitDown,
    Zoom,
    Close,
}

impl HeaderButton {
    const ALL: [Self; 4] = [Self::SplitRight, Self::SplitDown, Self::Zoom, Self::Close];

    /// The name of the button in its element id and debug selector.
    fn name(self) -> &'static str {
        match self {
            Self::SplitRight => "pane-split-right",
            Self::SplitDown => "pane-split-down",
            Self::Zoom => "pane-zoom",
            Self::Close => "pane-close",
        }
    }

    /// What the tooltip of the button says, and the command whose key,
    /// as it is bound now, does the same for the focused pane.
    fn tooltip(self) -> (&'static str, Box<dyn gpui::Action>) {
        match self {
            Self::SplitRight => ("Split Right", Box::new(SplitRight)),
            Self::SplitDown => ("Split Down", Box::new(SplitDown)),
            Self::Zoom => ("Zoom", Box::new(ToggleZoom)),
            Self::Close => ("Close Pane", Box::new(crate::tab_group::Close)),
        }
    }

    fn icon(self, color: Hsla, side: f32) -> AnyElement {
        match self {
            Self::SplitRight => icons::split(false, color, side).into_any_element(),
            Self::SplitDown => icons::split(true, color, side).into_any_element(),
            Self::Zoom => icons::maximize(color, side).into_any_element(),
            Self::Close => icons::close(color, side).into_any_element(),
        }
    }

    /// Does what the button does to pane `id`. The press has given the
    /// pane the focus already.
    fn press(
        self,
        grid: &mut PaneGrid,
        id: PaneId,
        window: &mut Window,
        cx: &mut Context<PaneGrid>,
    ) {
        match self {
            Self::SplitRight => grid.split_at(id, SplitDirection::Right, window, cx),
            Self::SplitDown => grid.split_at(id, SplitDirection::Down, window, cx),
            Self::Zoom => {
                grid.focus(id, window, cx);
                grid.toggle_zoom(cx);
            }
            // As Cmd-W does: Cmd-Shift-T opens the pane again.
            Self::Close => grid.close(id, true, window, cx),
        }
    }
}

/// The space before the name in the header of a pane, in points.
const HEADER_PADDING_LEFT: f32 = 10.;
/// The space after the last button in the header of a pane, in points.
const HEADER_PADDING_RIGHT: f32 = 3.;
/// The space between the name and the buttons in the header of a pane.
const HEADER_GAP: f32 = 8.;
/// The space between two buttons in the header of a pane.
const HEADER_BUTTON_GAP: f32 = 1.;

/// How many of the buttons fit in a header `width` wide whose buttons
/// are `side` square, with no room left for the name.
fn header_buttons_that_fit(width: Pixels, side: f32) -> usize {
    let room = f32::from(width) - HEADER_PADDING_LEFT - HEADER_PADDING_RIGHT - HEADER_GAP
        + HEADER_BUTTON_GAP;
    let fit = (room / (side + HEADER_BUTTON_GAP)).floor().max(0.) as usize;
    fit.min(HeaderButton::ALL.len())
}

impl PaneGrid {
    /// The header row of pane `id`: the program and its directory at the
    /// left, the buttons at the right. The buttons are faint until the
    /// mouse is over the header, so they are found without taking the eye
    /// from the terminals.
    ///
    /// A header `width` wide that has no room for all the buttons shows
    /// the last of them that fit, so the close button is the last to go.
    fn header_element(&self, id: PaneId, width: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let theme = &self.theme.panes;
        let header = self.header(id, cx);
        let group = SharedString::from(format!("pane-header-{}", id.get()));
        let button_side = crate::design::pane_header_button(theme.font_size);
        let icon_side = (button_side - 6.).max(8.);
        let zoomed = self.tree.zoomed() == Some(id);
        let fit = header_buttons_that_fit(width, button_side);
        let hidden = HeaderButton::ALL.len() - fit;
        let hidden_by_zoom = zoomed
            .then(|| self.hidden_by_zoom_element(id, cx))
            .flatten();
        let buttons = HeaderButton::ALL.into_iter().skip(hidden).map(|button| {
            let (text, command) = button.tooltip();
            let key = crate::keymap::shortcut(command.as_ref(), cx).unwrap_or_default();
            let name = button.name();
            div()
                .id((name, id.get()))
                .debug_selector(move || format!("{name}-{}", id.get()))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(button_side))
                .rounded(px(RADIUS_CONTROL))
                .cursor_pointer()
                .opacity(0.45)
                .group_hover(group.clone(), |style| style.opacity(1.))
                .hover(|style| style.bg(hsla(theme.button_hover_background)))
                .when(zoomed && matches!(button, HeaderButton::Zoom), |zoom| {
                    zoom.bg(hsla(theme.button_hover_background))
                })
                .tooltip(Tooltip::with_shortcut(text, key, self.theme.menu.clone()))
                .on_click(
                    cx.listener(move |grid, _, window, cx| button.press(grid, id, window, cx)),
                )
                .child(button.icon(hsla(theme.button_text), icon_side))
        });
        let (name, detail) =
            header.map_or((None, None), |header| (Some(header.name), header.detail));
        let bot = self.bot_face(id, cx).map(|(bot, character)| {
            let pane = id.get();
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .child(
                    crate::character::picture(character, crate::character::HEADER_SIDE)
                        .debug_selector(move || {
                            format!("pane-bot-character-{pane}-{}", character.name())
                        }),
                )
                .child(
                    div()
                        .debug_selector(move || format!("pane-bot-name-{pane}"))
                        .child(bot),
                )
        });
        // The name and the directory are what is grabbed to move the
        // pane, and the buttons are not, so that a press on a button
        // stays a press however the hand shakes.
        let dragged = DraggedPane {
            grid: cx.entity_id(),
            pane: id,
            label: name.clone().unwrap_or_else(|| "pane".to_owned()),
            theme: theme.clone(),
        };
        div()
            .id(("pane-header", id.get()))
            .debug_selector(move || format!("pane-header-{}", id.get()))
            .group(group.clone())
            .size_full()
            .flex()
            .items_center()
            .gap(px(HEADER_GAP))
            .pl(px(HEADER_PADDING_LEFT))
            .pr(px(HEADER_PADDING_RIGHT))
            .font_family(theme.font_family.clone())
            .text_size(px(small_text(theme.font_size)))
            .text_color(hsla(theme.header_text))
            // The header's menu is the pane's.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    cx.emit(PaneGridEvent::MenuRequested(id, event.position));
                }),
            )
            .child(
                div()
                    .id(("pane-title", id.get()))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .gap(px(6.))
                    .overflow_hidden()
                    .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                    .children(bot)
                    .children(self.program_icon(id, cx).map(|icon| {
                        div()
                            .debug_selector(move || {
                                format!("pane-icon-{}-{}", id.get(), icon.name())
                            })
                            .flex_none()
                            .child({
                                let square = theme.program_colors.of(icon);
                                icons::program(
                                    icon,
                                    hsla(square),
                                    hsla(ProgramColors::mark_on(square)),
                                    theme.font_size,
                                )
                            })
                    }))
                    .children(name.map(|name| div().flex_none().child(name)))
                    .children(detail.map(|detail| div().min_w_0().truncate().child(detail))),
            )
            .children(hidden_by_zoom)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(HEADER_BUTTON_GAP))
                    .children(buttons),
            )
            .into_any_element()
    }
}

impl PaneGrid {
    /// What the header of the zoomed pane `id` says of the panes it hides:
    /// their names, and a button that shows them again. Nothing when it
    /// hides none.
    fn hidden_by_zoom_element(&self, id: PaneId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hidden = self.hidden_by_zoom(cx);
        if hidden.is_empty() {
            return None;
        }
        let theme = &self.theme.panes;
        let key = crate::keymap::shortcut(&ToggleZoom, cx).unwrap_or_default();
        let unzoom = div()
            .id(("pane-unzoom", id.get()))
            .debug_selector(move || format!("pane-unzoom-{}", id.get()))
            .flex_none()
            .px(px(6.))
            .rounded(px(RADIUS_CONTROL))
            .border_1()
            .border_color(hsla(theme.header_border))
            .cursor_pointer()
            .hover(|style| style.bg(hsla(theme.button_hover_background)))
            .tooltip(Tooltip::with_shortcut(
                "Unzoom",
                key,
                self.theme.menu.clone(),
            ))
            .on_click(cx.listener(move |grid, _, window, cx| {
                if grid.tree.zoomed() == Some(id) {
                    grid.focus(id, window, cx);
                    grid.toggle_zoom(cx);
                }
            }))
            .child("Unzoom");
        Some(
            div()
                .debug_selector(|| "pane-hidden-by-zoom".into())
                .flex()
                .min_w_0()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(format!("Hidden: {}", hidden.join(", "))),
                )
                .child(unzoom)
                .into_any_element(),
        )
    }
}

impl Render for PaneGrid {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panes = self
            .tree
            .panes()
            .into_iter()
            // A pane the peek shows is drawn there, and not here too.
            .filter(|id| Some(*id) != self.hidden)
            .filter_map(|id| Some((id, self.panes.get(&id)?.view())))
            .collect::<Vec<_>>();
        let headers = if self.theme.panes.header {
            let places = self.places();
            panes
                .iter()
                .map(|(id, _)| {
                    let width = places
                        .iter()
                        .find(|(pane, _)| pane == id)
                        .map_or(Pixels::ZERO, |(_, place)| place.frame.size.width);
                    (*id, self.header_element(*id, width, cx))
                })
                .collect()
        } else {
            Vec::new()
        };
        let ratio_badge = self.drag_ratio_label().map(|label| {
            let palette = &self.theme.command_palette;
            div()
                .absolute()
                .top(px(10.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .relative()
                        .overflow_hidden()
                        .px(px(10.))
                        .py(px(3.))
                        .rounded_full()
                        .bg(hsla(palette.background))
                        .border_1()
                        .border_color(hsla(palette.accent))
                        .shadow_md()
                        .font_family(palette.font_family.clone())
                        .text_size(px(crate::theme::small_text(palette.font_size)))
                        .text_color(hsla(palette.text))
                        .child(crate::design::top_highlight_bar(palette.background))
                        .child(label),
                )
        });
        div()
            .relative()
            .size_full()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &SplitRight, window, cx| {
                this.split(SplitDirection::Right, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SplitDown, window, cx| {
                this.split(SplitDirection::Down, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusLeft, window, cx| {
                this.focus_neighbor(Direction::Left, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusRight, window, cx| {
                this.focus_neighbor(Direction::Right, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusUp, window, cx| {
                this.focus_neighbor(Direction::Up, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusDown, window, cx| {
                this.focus_neighbor(Direction::Down, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ResizeLeft, _, cx| this.resize_focused(Direction::Left, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ResizeRight, _, cx| {
                    this.resize_focused(Direction::Right, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &ResizeUp, _, cx| this.resize_focused(Direction::Up, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ResizeDown, _, cx| this.resize_focused(Direction::Down, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleZoom, _, cx| this.toggle_zoom(cx)))
            .on_action(cx.listener(|this, _: &EqualizePanes, _, cx| this.equalize(cx)))
            .on_action(cx.listener(|this, _: &OpenBrowser, window, cx| {
                this.open_browser_beside_focused(window, cx)
            }))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedPane>, _, cx| {
                    let dragged = event.drag(cx).clone();
                    this.drag_pane_over(&dragged, event.event.position, cx);
                }),
            )
            .on_drop(cx.listener(|this, dragged: &DraggedPane, window, cx| {
                this.drop_pane(dragged, window.mouse_position(), window, cx)
            }))
            .child(GridElement {
                grid: cx.entity(),
                tree: self.tree.clone(),
                panes,
                headers,
                dragging: self.drag.map(|(_, side)| side),
                // Shown only while a drag is on: a drag that ends outside
                // the window may leave no up event to clear it.
                drop: self.drop.filter(|_| cx.has_active_drag()),
                marked: self.marked.clone(),
                dimmed: self.dimmed_panes().into_iter().collect(),
                dim: hsla(self.theme.terminal.background).opacity(self.theme.panes.unfocused_dim),
                colors: self.theme.panes.clone(),
                background: hsla(self.theme.terminal.background)
                    .opacity(self.theme.terminal.background_alpha),
                header_background: hsla(self.theme.panes.header_background)
                    .opacity(self.theme.terminal.background_alpha),
            })
            .children(ratio_badge)
    }
}

/// Lays out and paints the panes and borders of a [`PaneGrid`].
struct GridElement {
    grid: Entity<PaneGrid>,
    /// The tree as of this frame.
    tree: PaneTree,
    panes: Vec<(PaneId, AnyView)>,
    /// The header row of each pane, when panes have one.
    headers: Vec<(PaneId, AnyElement)>,
    /// The side of the border being dragged.
    dragging: Option<Direction>,
    /// The pane and side a pane dragged by its header goes to.
    drop: Option<(PaneId, Direction)>,
    /// The panes outlined in the attention color.
    marked: HashSet<PaneId>,
    /// The panes without the focus, painted over with `dim`.
    dimmed: HashSet<PaneId>,
    /// The terminal background, at the opacity of the theme's dim.
    dim: Hsla,
    /// The colors of the frames and the headers in this frame.
    colors: PaneTheme,
    /// What the frame is filled with around the terminal: the terminal's
    /// background.
    background: Hsla,
    header_background: Hsla,
}

/// A pane as laid out for this frame.
struct PlacedPane {
    id: PaneId,
    place: PaneParts,
    content: AnyElement,
    header: Option<AnyElement>,
    /// Tells whether a click is on the pane, frame and header included,
    /// and not on what floats over it.
    hitbox: Hitbox,
}

struct GridPrepaint {
    panes: Vec<PlacedPane>,
    borders: Vec<(PaneBorder, Hitbox)>,
}

impl Element for GridElement {
    type RequestLayoutState = ();
    type PrepaintState = GridPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> GridPrepaint {
        // The headers were laid out for the bounds of the last frame: with
        // other bounds, the buttons that fit may be others.
        let moved = self.grid.update(cx, |grid, _| {
            let moved = grid.bounds != bounds;
            grid.bounds = bounds;
            moved
        });
        if moved {
            // After the frame: a view that asks to be drawn while the
            // window is drawn gets no frame of its own. The next frame
            // has the same bounds, so it asks no more.
            let grid = self.grid.clone();
            window.defer(cx, move |_, cx| grid.update(cx, |_, cx| cx.notify()));
        }
        crate::pane_area::measured(bounds, window, cx);
        let placed = pane_places(&self.tree, bounds, header_height(&self.colors));
        let mut headers = std::mem::take(&mut self.headers);
        let mut panes = Vec::with_capacity(placed.len());
        let definite = |bounds: Bounds<Pixels>| {
            size(
                AvailableSpace::Definite(bounds.size.width),
                AvailableSpace::Definite(bounds.size.height),
            )
        };
        for (id, place) in placed {
            let Some((_, view)) = self.panes.iter().find(|(pane, _)| *pane == id) else {
                continue;
            };
            // Under the pane's own hitboxes, which do not block it.
            let hitbox = window.insert_hitbox(place.frame, HitboxBehavior::Normal);
            let mut content = view.clone().into_any_element();
            content.prepaint_as_root(place.content.origin, definite(place.content), window, cx);
            let header = place.header.and_then(|bounds| {
                let index = headers.iter().position(|(pane, _)| *pane == id)?;
                let (_, mut header) = headers.swap_remove(index);
                header.prepaint_as_root(bounds.origin, definite(bounds), window, cx);
                Some(header)
            });
            panes.push(PlacedPane {
                id,
                place,
                content,
                header,
                hitbox,
            });
        }
        // After the panes, so that a border is grabbed before the pane
        // under it.
        let borders = self
            .tree
            .borders(tab_size(bounds))
            .into_iter()
            .map(|border| {
                let grab = border_bounds(&border, bounds.origin);
                let hitbox = window.insert_hitbox(grab, HitboxBehavior::Normal);
                (border, hitbox)
            })
            .collect();
        GridPrepaint { panes, borders }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut GridPrepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focused = self.tree.focused();
        let several = prepaint.panes.len() > 1;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let top = Corners {
                top_left: RADIUS,
                top_right: RADIUS,
                ..Corners::default()
            };
            let bottom = Corners {
                bottom_left: RADIUS,
                bottom_right: RADIUS,
                ..Corners::default()
            };
            // The headers before the panes: GPUI looks the keys of the
            // commands up in the contexts of what was painted last, which
            // has to be a pane.
            for pane in &mut prepaint.panes {
                let PaneParts {
                    frame,
                    header,
                    content,
                } = pane.place;
                // The frame's background above and below the content,
                // which does not paint over it: a background seen through
                // would be painted twice.
                match header {
                    Some(header) => {
                        window.paint_quad(fill(header, self.header_background).corner_radii(top));
                        let line = Bounds::new(
                            point(header.left(), header.bottom() - LINE),
                            size(header.size.width, LINE),
                        );
                        window.paint_quad(fill(line, hsla(self.colors.header_border)));
                    }
                    None => {
                        let strip =
                            Bounds::from_corners(frame.origin, point(frame.right(), content.top()));
                        window.paint_quad(fill(strip, self.background).corner_radii(top));
                    }
                }
                let strip = Bounds::from_corners(
                    point(frame.left(), content.bottom()),
                    frame.bottom_right(),
                );
                window.paint_quad(fill(strip, self.background).corner_radii(bottom));
                if let Some(element) = pane.header.as_mut() {
                    element.paint(window, cx);
                }
            }
            for pane in &mut prepaint.panes {
                pane.content.paint(window, cx);
                // Over the header and the content, under the outline. One
                // quad, painted only for the panes that do not take the
                // keys, so typing in the focused pane does no more work.
                if self.dimmed.contains(&pane.id) {
                    let frame = pane.place.frame;
                    window.paint_quad(fill(frame, self.dim).corner_radii(RADIUS));
                }
                // A pane that needs the user says so even while it has
                // the focus in a window in the back.
                let color = if self.marked.contains(&pane.id) {
                    self.colors.attention
                } else if several && pane.id == focused {
                    self.colors.focus_outline
                } else {
                    self.colors.divider
                };
                let ring =
                    outline(pane.place.frame, hsla(color), BorderStyle::Solid).corner_radii(RADIUS);
                window.paint_quad(ring.border_widths(LINE));
            }
            if let Some((target, side)) = self.drop
                && let Some(pane) = prepaint.panes.iter().find(|pane| pane.id == target)
            {
                let half = drop_half(pane.place.frame, side);
                let color = hsla(self.colors.focus_outline);
                window.paint_quad(fill(half, color.opacity(PANE_DROP_ALPHA)).corner_radii(RADIUS));
                let ring = outline(half, color, BorderStyle::Solid).corner_radii(RADIUS);
                window.paint_quad(ring.border_widths(LINE));
            }
            for (border, hitbox) in &prepaint.borders {
                window.set_cursor_style(resize_cursor(border.side), hitbox);
            }
        });
        if let Some(side) = self.dragging {
            window.set_window_cursor_style(resize_cursor(side));
        }

        let grabs: Vec<_> = prepaint
            .borders
            .iter()
            .map(|(border, hitbox)| (border.pane, border.side, hitbox.clone()))
            .collect();
        let panes: Vec<_> = prepaint
            .panes
            .iter()
            .map(|pane| (pane.id, pane.hitbox.clone()))
            .collect();
        let grid = self.grid.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                return;
            }
            if let Some((pane, side, _)) = grabs.iter().find(|(_, _, hit)| hit.is_hovered(window)) {
                let (pane, side) = (*pane, *side);
                grid.update(cx, |grid, cx| {
                    grid.drag = Some((pane, side));
                    cx.notify();
                });
                cx.stop_propagation();
            } else if let Some((id, _)) = panes.iter().find(|(_, hit)| hit.is_hovered(window)) {
                // A click on what floats over the pane, such as the form
                // for a new task, is not one on the pane.
                let id = *id;
                grid.update(cx, |grid, cx| grid.focus(id, window, cx));
            }
        });
        let grid = self.grid.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
            if phase != DispatchPhase::Bubble || grid.read(cx).drag.is_none() {
                return;
            }
            grid.update(cx, |grid, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    grid.drag_to(event.position, cx);
                } else {
                    // The button was let go where no up event reached the
                    // window.
                    grid.drag = None;
                    cx.notify();
                }
            });
        });
        let grid = self.grid.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble
                && event.button == MouseButton::Left
                && (grid.read(cx).drag.is_some() || grid.read(cx).drop.is_some())
            {
                grid.update(cx, |grid, cx| {
                    grid.drag = None;
                    grid.drop = None;
                    cx.notify();
                });
            }
        });
    }
}

fn resize_cursor(side: Direction) -> CursorStyle {
    match side {
        Direction::Right | Direction::Left => CursorStyle::ResizeLeftRight,
        Direction::Up | Direction::Down => CursorStyle::ResizeUpDown,
    }
}

#[cfg(test)]
mod snap_tests {
    use super::snap_position;

    #[test]
    fn snaps_near_half_and_thirds_and_leaves_other_positions_alone() {
        assert_eq!(snap_position(496., 1000.), 500.);
        assert_eq!(snap_position(505., 1000.), 500.);
        assert!((snap_position(330., 1000.) - 1000. / 3.).abs() < 0.01);
        assert_eq!(snap_position(420., 1000.), 420.);
    }
}

#[cfg(test)]
mod place_tests {
    use benterm_layout::{PaneTree, Size as TabSize, SplitDirection};
    use gpui::{Bounds, point, px, size};

    use super::{
        GRAB, MIN_PANE, border_bounds, header_directory, header_text, pane_place, tree_places,
    };
    use crate::design::PANE_GAP;

    fn grid_area() -> Bounds<gpui::Pixels> {
        Bounds::new(point(px(240.), px(40.)), size(px(800.), px(600.)))
    }

    /// The frame leaves half the gap to each side, the header is at the
    /// top of the frame, and the terminal is inside the frame's line and
    /// below the header.
    #[test]
    fn a_pane_has_a_frame_with_its_header_above_its_content() {
        let place = Bounds::new(point(px(240.), px(40.)), size(px(400.), px(300.)));
        let parts = pane_place(place, Some(px(26.)));
        let half = px(PANE_GAP / 2.);
        assert_eq!(parts.frame.origin, place.origin + point(half, half));
        assert_eq!(
            parts.frame.size,
            size(place.size.width - half * 2., place.size.height - half * 2.)
        );
        let header = parts.header.expect("the pane has a header");
        assert_eq!(header.origin, parts.frame.origin);
        assert_eq!(header.size, size(parts.frame.size.width, px(26.)));
        assert_eq!(parts.content.top(), header.bottom());
        assert!(parts.content.left() > parts.frame.left());
        assert!(parts.content.right() < parts.frame.right());
        assert!(parts.content.bottom() < parts.frame.bottom());

        let bare = pane_place(place, None);
        assert_eq!(bare.frame, parts.frame);
        assert_eq!(bare.header, None);
        assert!(bare.content.top() > bare.frame.top());
        assert!(bare.content.top() < parts.content.top());
        assert_eq!(bare.content.bottom(), parts.content.bottom());
    }

    /// The border between two panes is grabbed in the whole gap between
    /// their frames, which is as wide as the grab was before panes had
    /// frames.
    #[test]
    fn the_gap_between_two_frames_is_where_their_border_is_grabbed() {
        assert_eq!(GRAB * 2., px(PANE_GAP));
        let mut tree = PaneTree::new(MIN_PANE);
        let tab = TabSize::new(800, 600);
        tree.split(tree.focused(), SplitDirection::Right, tab)
            .expect("the tab has room");
        let area = grid_area();
        let frames: Vec<_> = tree_places(&tree, area)
            .into_iter()
            .map(|(_, place)| pane_place(place, Some(px(26.))).frame)
            .collect();
        let [left, right] = frames[..] else {
            panic!("two panes");
        };
        assert_eq!(right.left() - left.right(), px(PANE_GAP));
        let [border] = tree.borders(tab)[..] else {
            panic!("one border");
        };
        let grab = border_bounds(&border, area.origin);
        assert_eq!(grab.left(), left.right());
        assert_eq!(grab.right(), right.left());
    }

    #[test]
    fn the_header_shows_no_control_characters() {
        let shown = header_text("page\n\u{1b}]0;title\u{7}\r\u{9b}end");
        assert!(!shown.chars().any(char::is_control), "{shown:?}");
        assert!(
            shown.starts_with("page") && shown.ends_with("end"),
            "{shown:?}"
        );
        assert_eq!(header_text("~/src/アプリ"), "~/src/アプリ");
    }

    #[test]
    fn the_header_shows_a_directory_below_home_from_the_tilde() {
        use std::path::Path;
        let home = Some(Path::new("/home/u/me"));
        assert_eq!(header_directory(Path::new("/home/u/me"), home), "~");
        assert_eq!(
            header_directory(Path::new("/home/u/me/src/app"), home),
            "~/src/app"
        );
        assert_eq!(header_directory(Path::new("/tmp/x"), home), "/tmp/x");
        assert_eq!(header_directory(Path::new("/tmp/x"), None), "/tmp/x");
        // What the terminal's side names cannot break the header's line
        // or send it escapes.
        let shown = header_directory(Path::new("/tmp/a\nb\x1b[31mc\t"), home);
        assert!(!shown.chars().any(char::is_control), "{shown:?}");
        assert!(
            shown.starts_with("/tmp/a") && shown.contains("[31mc"),
            "{shown:?}"
        );
        // A directory beside home that starts with its name is not in it.
        assert_eq!(
            header_directory(Path::new("/home/u/me2"), home),
            "/home/u/me2"
        );
    }
}
