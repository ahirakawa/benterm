//! The shelf under the title bar, with `[ui] crew_shelf = true`: a card
//! for each session and bot with its icon, its title, where it is and
//! the word of its state. A press on a card goes to the session's pane
//! or opens the peek. A card that asks a permission opens a bubble with
//! the whole command, answered with Allow and Deny as the session list
//! answers it, and only once from both. The cards that do not fit go
//! into a bundle, which opens a list. The shelf is put away with a key,
//! and the terminal takes its height.
//!
//! The window is a real one, the programs are real, and the agents'
//! states come from made-up hook events over the real socket.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use benterm_agent::WaitReason;
use benterm_ipc::{
    Client, ClientError, Method, PaneId as ApiPaneId, PermissionAsk, ReadOutput, ReportHook,
    SpawnAgent,
};
use benterm_layout::{PaneId, WorkspaceId};
use benterm_task::{
    BotAsks, BotQuestion, BotStore, BotValues, bot_asks_path_beside, bots_path_beside,
};
use benterm_terminal::PtyConfig;
use benterm_ui::session_rows::{SessionRow, SessionState};
use benterm_ui::settings::ConfigFeed;
use benterm_ui::{BentermWindow, StartedTerminal, ToggleCrewShelf, bind_keys, ipc};
use gpui::{Bounds, Modifiers, Pixels, TestAppContext, VisualTestContext, WindowHandle, px, size};

const TIMEOUT: Duration = Duration::from_secs(10);

/// The settings that put the shelf up.
const SHELF: &str = "[ui]\ncrew_shelf = true\nworkspace_rack = false\n";

/// What the agents behind the window run: a shell that reads lines.
const ANSWERS: &str = r#"stty -echo; echo ready; while read line; do echo "> $line"; done"#;

/// A command longer than a line of the bubble, as the hook tells it.
const LONG_ASK: &str = "Bash: find ./secrets/tokens -name \"*.old\" -mtime +90 -print -delete && terraform -chdir=envs/staging plan -var-file=staging.tfvars -out=plan.out";

/// The script of the first pane: it shows a screen that tells no state,
/// so that the hooks alone tell it, and then tells what it is given: the
/// first byte, and whatever else comes in the second after it, as `got:`
/// and the bytes in hex.
fn asker(asked: &Path) -> String {
    let asked = asked.display();
    format!(
        r#"#!/bin/sh
mkdir '{asked}' 2>/dev/null || exec /bin/sh -c '{ANSWERS}'
stty raw -echo
printf 'waiting\r\n'
first=$(dd bs=1 count=1 2>/dev/null | od -An -tx1 | tr -d ' \n')
stty min 0 time 10
then=$(dd bs=64 count=1 2>/dev/null | od -An -tx1 | tr -d ' \n')
printf '\r\ngot:%s%s.\r\n' "$first" "$then"
while :; do sleep 1; done
"#
    )
}

struct Benterm {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
    socket: PathBuf,
    _dir: tempfile::TempDir,
}

/// Opens a window with the settings `config`, whose first pane runs a
/// script that tells what it is given, with the bots named `bots`.
fn open(cx: &mut TestAppContext, config: &str, bots: &[&str]) -> Benterm {
    let here = here();
    let bots: Vec<(&str, Vec<PathBuf>)> = bots
        .iter()
        .map(|name| (*name, vec![here.clone()]))
        .collect();
    open_with(cx, config, &bots)
}

/// The repository the panes of the tests are in, as the bots of [`open`]
/// look after: the directory the tests run in.
fn here() -> PathBuf {
    std::env::current_dir().unwrap().canonicalize().unwrap()
}

/// As [`open`], with bots that look after the repositories given.
fn open_with(cx: &mut TestAppContext, config: &str, bots: &[(&str, Vec<PathBuf>)]) -> Benterm {
    open_asked(cx, config, bots, &[])
}

/// As [`open_with`], with the questions `asks` of the bots named in
/// them waiting in Needs You.
fn open_asked(
    cx: &mut TestAppContext,
    config: &str,
    bots: &[(&str, Vec<PathBuf>)],
    asks: &[(&str, &str)],
) -> Benterm {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let socket = dir.path().join("benterm.sock");
    let session = dir.path().join("session.json");
    for (name, repositories) in bots {
        BotStore::open(Some(&bots_path_beside(&session)))
            .create(BotValues {
                name: (*name).into(),
                repositories: repositories.clone(),
                ..BotValues::default()
            })
            .unwrap();
    }
    for (bot, question) in asks {
        BotAsks::open(Some(&bot_asks_path_beside(&session)))
            .ask(
                bot,
                vec![BotQuestion {
                    text: (*question).into(),
                    options: Vec::new(),
                }],
            )
            .unwrap();
    }
    let path = dir.path().join("claude");
    fs::write(&path, asker(&dir.path().join("asked"))).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    let mut pty = PtyConfig::command(path, Vec::<String>::new());
    pty.cwd = Some(here());
    let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
    let feed = ConfigFeed::new(benterm_config::parse(config).unwrap());
    let window = cx
        .update(|cx| {
            ipc::open_session_window(pty, start, Some(socket.clone()), Some(session), feed, cx)
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    let mut benterm = Benterm {
        window,
        cx,
        socket,
        _dir: dir,
    };
    let pane = benterm.front();
    benterm.wait_until("the first pane's program", |benterm| {
        benterm.screen(pane).contains("waiting")
    });
    benterm
}

impl Benterm {
    fn root<T>(&mut self, read: impl FnOnce(&BentermWindow, &gpui::App) -> T) -> T {
        self.window.read_with(&self.cx, read).unwrap()
    }

    fn pass_time(&mut self) {
        self.cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
        self.cx.executor().advance_clock(Duration::from_millis(5));
        self.cx.run_until_parked();
    }

    fn wait_until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.pass_time();
        }
    }

    fn call<M>(&mut self, request: M) -> Result<M::Output, ClientError>
    where
        M: Method + Send + 'static,
        M::Output: Send + 'static,
    {
        let (sender, answer) = mpsc::channel();
        let socket = self.socket.clone();
        std::thread::spawn(move || {
            let result = Client::connect(socket)
                .map_err(ClientError::Io)
                .and_then(|mut client| client.call(&request));
            let _ = sender.send(result);
        });
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.pass_time();
            if let Ok(result) = answer.recv_timeout(Duration::from_millis(5)) {
                return result;
            }
            assert!(Instant::now() < deadline, "no answer before the timeout");
        }
    }

    fn draw(&mut self) {
        self.cx.run_until_parked();
        let _ = self
            .window
            .update(&mut self.cx, |_, window, _| window.refresh());
        self.cx.run_until_parked();
    }

    fn bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        self.draw();
        let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.cx.debug_bounds(selector)
    }

    fn drawn(&mut self, selector: &str) -> bool {
        self.bounds(selector).is_some()
    }

    fn click(&mut self, selector: &str) {
        let bounds = self
            .bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        self.cx.simulate_click(bounds.center(), Modifiers::none());
        self.cx.run_until_parked();
    }

    fn resize(&mut self, width: f32) {
        self.cx.simulate_resize(size(px(width), px(800.)));
        self.draw();
    }

    fn rows(&mut self) -> Vec<SessionRow> {
        self.root(|root, cx| root.session_rows(cx))
    }

    fn front(&mut self) -> PaneId {
        self.root(|root, cx| root.grid(cx).read(cx).focused())
    }

    /// The bounds of the pane `pane` in the selected tab.
    fn pane_bounds(&mut self, pane: PaneId) -> Bounds<Pixels> {
        self.draw();
        self.root(|root, cx| {
            root.grid(cx)
                .read(cx)
                .pane_bounds()
                .into_iter()
                .find(|(id, _)| *id == pane)
                .map(|(_, bounds)| bounds)
                .expect("the pane is drawn")
        })
    }

    fn screen(&mut self, pane: PaneId) -> String {
        let pane = ApiPaneId::new(pane.get());
        self.call(ReadOutput { pane, lines: None }).unwrap().text
    }

    /// Starts an agent behind the window, and waits for its row.
    fn spawn(&mut self, name: &str) -> PaneId {
        let parent = self.front();
        let request = SpawnAgent {
            name: name.into(),
            command: vec!["/bin/sh".into(), "-c".into(), ANSWERS.into()],
            parent: Some(ApiPaneId::new(parent.get())),
            ..SpawnAgent::default()
        };
        let number = self.call(request).expect("the agent starts").pane.get();
        self.wait_until("the row", |benterm| {
            benterm.rows().iter().any(|row| row.pane.get() == number)
        });
        self.rows()
            .into_iter()
            .find(|row| row.pane.get() == number)
            .unwrap()
            .pane
    }

    fn hook(&mut self, pane: PaneId, event: &str, ask: Option<PermissionAsk>) {
        let hook = ReportHook {
            pane: ApiPaneId::new(pane.get()),
            agent: "claude".into(),
            event: event.into(),
            tool_name: (event == "PermissionRequest").then(|| "Bash".into()),
            notification_type: None,
            session_id: Some("s1".into()),
            agent_id: None,
            tool_input: None,
            tool_response: None,
            ask,
        };
        self.call(hook).unwrap();
    }

    fn state(&mut self, pane: PaneId) -> Option<SessionState> {
        self.rows()
            .into_iter()
            .find(|row| row.pane == pane)
            .map(|row| row.state)
    }

    /// Makes the agent of `pane` at work.
    fn work(&mut self, pane: PaneId) {
        self.hook(pane, "UserPromptSubmit", None);
        self.wait_until("the agent at work", |benterm| {
            benterm.state(pane) == Some(SessionState::Working)
        });
    }

    /// The agent of `pane` asks a permission, and the hook tells `ask`
    /// of it.
    fn ask(&mut self, pane: PaneId, ask: Option<PermissionAsk>) {
        self.hook(pane, "UserPromptSubmit", None);
        self.hook(pane, "PermissionRequest", ask);
        self.wait_until("the permission", |benterm| {
            benterm.state(pane) == Some(SessionState::Waiting(WaitReason::Permission))
        });
    }

    /// What the first pane's program was given, once it tells.
    fn given(&mut self) -> String {
        let pane = self.front();
        self.wait_until("the script to tell what it got", |benterm| {
            benterm.screen(pane).contains("got:")
        });
        let screen = self.screen(pane);
        let start = screen.find("got:").unwrap() + "got:".len();
        let end = start + screen[start..].find('.').unwrap();
        screen[start..end].to_owned()
    }

    /// The position on the shelf of the card of `pane`.
    fn card_of(&mut self, pane: PaneId) -> usize {
        self.draw();
        self.root(|root, cx| root.shelf_cards(cx))
            .iter()
            .position(|card| *card == pane)
            .expect("the session has a card on the shelf")
    }
}

fn whole(line: &str) -> Option<PermissionAsk> {
    Some(PermissionAsk {
        line: line.into(),
        whole: true,
    })
}

fn inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.left() >= outer.left()
        && inner.right() <= outer.right()
        && inner.top() >= outer.top()
        && inner.bottom() <= outer.bottom()
}

#[gpui::test]
fn without_the_setting_there_is_no_shelf(cx: &mut TestAppContext) {
    let mut benterm = open(
        cx,
        "[ui]\ncrew_shelf = false\nworkspace_rack = false\n",
        &[],
    );
    let front = benterm.front();
    benterm.work(front);
    assert!(!benterm.drawn("crew-shelf"));
    assert!(!benterm.drawn("shelf-card-0"));
    // The sidebar's sessions are as they were.
    assert!(benterm.drawn("session-title-0"));
}

#[gpui::test]
fn the_shelf_is_under_the_tab_bar_and_over_the_panes(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    let front = benterm.front();
    benterm.work(front);
    let shelf = benterm.bounds("crew-shelf").expect("the shelf is drawn");
    let bar = benterm.bounds("tab-bar").unwrap();
    let pane = benterm.pane_bounds(front);
    assert!(shelf.top() >= bar.bottom(), "{shelf:?} under {bar:?}");
    assert!(pane.top() >= shelf.bottom(), "{pane:?} under {shelf:?}");
    // Right of the sidebar, whose Sessions part stays in this step.
    let sidebar = benterm.bounds("sidebar").unwrap();
    assert!(shelf.left() >= sidebar.right());
    assert!(benterm.drawn("session-title-0"));
}

#[gpui::test]
fn put_away_the_shelf_gives_its_height_to_the_terminal(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    let front = benterm.front();
    benterm.work(front);
    let shelf = benterm.bounds("crew-shelf").unwrap();
    let before = benterm.pane_bounds(front);

    benterm.cx.dispatch_action(ToggleCrewShelf);
    assert!(!benterm.drawn("crew-shelf"));
    let after = benterm.pane_bounds(front);
    assert!(
        after.size.height >= before.size.height + shelf.size.height,
        "{after:?} from {before:?}"
    );

    benterm.cx.dispatch_action(ToggleCrewShelf);
    assert!(benterm.drawn("crew-shelf"));
    assert_eq!(benterm.pane_bounds(front), before);
}

#[gpui::test]
fn a_card_has_the_mark_the_title_the_place_and_the_state(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    let front = benterm.front();
    benterm.work(front);
    let card = benterm
        .bounds("shelf-card-0")
        .expect("a card for the agent");
    // The shelf asks for the marks of the sessions, as session_icons does.
    let mark = benterm.bounds("shelf-card-0-mark").unwrap();
    let title = benterm.bounds("shelf-card-0-title").unwrap();
    let place = benterm.bounds("shelf-card-0-place").unwrap();
    let state = benterm.bounds("shelf-card-0-state:Working").unwrap();
    for part in [mark, title, place, state] {
        assert!(inside(part, card), "{part:?} in {card:?}");
    }
    assert!(mark.right() <= title.left());
    assert!(title.bottom() <= place.top() + px(1.));
    assert!(place.bottom() <= state.top() + px(1.));
    assert!(benterm.drawn("session-mark-0:circle-1-dot"));
}

#[gpui::test]
fn the_card_of_an_agent_behind_the_window_opens_the_peek(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    let behind = benterm.spawn("helper");
    let at = benterm.card_of(behind);
    benterm.click(&format!("shelf-card-{at}"));
    assert_eq!(benterm.root(|root, _| root.peeked()), Some(behind));
}

#[gpui::test]
fn the_card_of_an_agent_in_a_pane_goes_to_its_pane(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    let front = benterm.front();
    benterm.work(front);
    // Another tab of the same workspace is in front.
    benterm.cx.simulate_keystrokes("cmd-t");
    benterm.draw();
    assert_ne!(benterm.front(), front);

    let at = benterm.card_of(front);
    benterm.click(&format!("shelf-card-{at}"));
    assert_eq!(benterm.front(), front);
}

impl Benterm {
    fn new_workspace(&mut self) -> WorkspaceId {
        self.window
            .update(&mut self.cx, |root, window, cx| {
                root.new_workspace(window, cx);
                root.selected_workspace()
            })
            .unwrap()
    }

    fn select(&mut self, id: WorkspaceId) {
        self.window
            .update(&mut self.cx, |root, window, cx| {
                root.select_workspace(id, window, cx)
            })
            .unwrap();
        self.draw();
    }

    fn bundled(&mut self) -> Vec<PaneId> {
        self.draw();
        self.root(|root, cx| root.shelf_bundled(cx))
    }

    fn cards(&mut self) -> Vec<PaneId> {
        self.draw();
        self.root(|root, cx| root.shelf_cards(cx))
    }
}

#[gpui::test]
fn the_shelf_has_cards_only_for_the_sessions_of_the_open_workspace(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    let front = benterm.front();
    let first = benterm.root(|root, _| root.selected_workspace());
    benterm.work(front);
    assert_eq!(benterm.cards(), vec![front]);

    let second = benterm.new_workspace();
    let other = benterm.front();
    benterm.work(other);
    // The session at work in the first workspace is not on the shelf.
    assert_eq!(benterm.cards(), vec![other]);
    assert!(benterm.bundled().is_empty());
    assert!(!benterm.drawn("shelf-bundle"));

    // The cards follow the workspace.
    benterm.select(first);
    assert_eq!(benterm.cards(), vec![front]);
    benterm.select(second);
    assert_eq!(benterm.cards(), vec![other]);
}

#[gpui::test]
fn a_session_of_another_workspace_that_waits_is_in_the_bundle(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    let front = benterm.front();
    let first = benterm.root(|root, _| root.selected_workspace());
    benterm.new_workspace();
    benterm.ask(front, whole(LONG_ASK));
    assert!(benterm.cards().is_empty());
    assert_eq!(benterm.bundled(), vec![front]);
    assert!(benterm.drawn("shelf-bundle-label:ほか 1 件"));
    assert!(benterm.drawn("shelf-bundle-note"));

    // From the list, Go goes to it.
    benterm.click("shelf-bundle");
    benterm.click("shelf-list-row-0");
    benterm.click("shelf-ask-go");
    assert_eq!(benterm.root(|root, _| root.selected_workspace()), first);
    assert_eq!(benterm.front(), front);
}

#[gpui::test]
fn only_the_bots_of_the_repository_of_the_workspace_have_cards(cx: &mut TestAppContext) {
    let elsewhere = tempfile::tempdir().unwrap();
    let elsewhere = elsewhere.path().canonicalize().unwrap();
    let mut benterm = open_with(
        cx,
        SHELF,
        &[
            ("keeper", vec![here()]),
            ("stranger", vec![elsewhere]),
            ("nobody", vec![]),
        ],
    );
    let front = benterm.front();
    benterm.wait_until("the directory of the pane", |benterm| {
        benterm.root(|root, cx| {
            root.focused_terminal(cx)
                .and_then(|view| view.read(cx).working_directory())
                .is_some()
        })
    });
    benterm.work(front);
    assert!(benterm.drawn("shelf-bot-0"));
    assert!(benterm.drawn("shelf-bot-0-state:Idle"));
    assert!(!benterm.drawn("shelf-bot-1"));
    assert!(!benterm.drawn("shelf-small-bot-0"));
    assert!(!benterm.drawn("shelf-bundle"));
}

#[gpui::test]
fn a_bot_has_a_card_with_its_picture_on_a_round_disc(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &["keeper"]);
    let card = benterm.bounds("shelf-bot-0").expect("a card for the bot");
    let disc = benterm.bounds("shelf-bot-0-disc").unwrap();
    let picture = benterm
        .bounds("shelf-bot-0-character-inari-kitsune")
        .unwrap();
    assert!(inside(disc, card));
    assert!(inside(picture, disc));
    assert_eq!(disc.size.width, disc.size.height);
    assert!(benterm.drawn("shelf-bot-0-name"));
    assert!(benterm.drawn("shelf-bot-0-state:Idle"));
}

#[gpui::test]
fn the_card_of_a_permission_opens_a_bubble_with_the_whole_command(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    let front = benterm.front();
    benterm.ask(front, whole(LONG_ASK));
    let at = benterm.card_of(front);
    assert!(benterm.drawn(&format!("shelf-card-{at}-state:Needs approval")));
    assert!(!benterm.drawn("shelf-ask"), "the bubble waits for a press");

    benterm.click(&format!("shelf-card-{at}"));
    let bubble = benterm.bounds("shelf-ask").expect("the bubble opens");
    assert_eq!(
        benterm.root(|root, _| root.shelf_ask_line()),
        Some(LONG_ASK.to_owned())
    );
    // Wrapped in the bubble, on more than one line.
    let command = benterm.bounds("shelf-ask-command").unwrap();
    assert!(inside(command, bubble));
    assert!(command.size.height > px(30.), "{command:?}");
    assert!(benterm.drawn("shelf-ask-allow"));
    assert!(benterm.drawn("shelf-ask-deny"));
    // The keyboard stays in the terminal.
    let focused = benterm.root(|root, cx| root.grid(cx).read(cx).focused());
    assert_eq!(focused, front);
}

#[gpui::test]
fn the_bubble_covers_no_name_of_the_shelf_or_the_sidebar(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    benterm.resize(1100.);
    let front = benterm.front();
    benterm.spawn("helper");
    benterm.ask(front, whole(LONG_ASK));
    let at = benterm.card_of(front);
    benterm.click(&format!("shelf-card-{at}"));
    let bubble = benterm.bounds("shelf-ask").unwrap();
    let shelf = benterm.bounds("crew-shelf").unwrap();
    let sidebar = benterm.bounds("sidebar").unwrap();
    let bar = benterm.bounds("tab-bar").unwrap();
    assert!(bubble.top() >= shelf.bottom(), "{bubble:?} under {shelf:?}");
    assert!(bubble.top() >= bar.bottom());
    assert!(
        bubble.left() >= sidebar.right(),
        "{bubble:?} right of {sidebar:?}"
    );
    assert!(bubble.right() <= px(1100.));
}

#[gpui::test]
fn allow_in_the_bubble_answers_once_and_the_row_sends_nothing_more(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    let front = benterm.front();
    benterm.ask(front, whole(LONG_ASK));
    let at = benterm.card_of(front);
    benterm.click(&format!("shelf-card-{at}"));
    benterm.click("shelf-ask-allow");
    // The bubble is answered, and gone.
    assert!(!benterm.drawn("shelf-ask"));
    // Allow of the sidebar's row of the same question sends nothing.
    benterm.click("session-allow-0");
    benterm.click("session-deny-0");
    // "1" and nothing after it, as Allow of the session list sends.
    assert_eq!(benterm.given(), "31");
}

#[gpui::test]
fn after_the_row_answered_the_bubble_sends_nothing_more(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    let front = benterm.front();
    benterm.ask(front, whole(LONG_ASK));
    let at = benterm.card_of(front);
    benterm.click(&format!("shelf-card-{at}"));
    benterm.click("session-deny-0");
    if benterm.drawn("shelf-ask-allow") {
        benterm.click("shelf-ask-allow");
    }
    assert_eq!(benterm.given(), "1b");
}

#[gpui::test]
fn an_ask_that_is_not_whole_has_no_allow_in_the_bubble(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    let front = benterm.front();
    benterm.ask(
        front,
        Some(PermissionAsk {
            line: "Bash: rm -rf ./build".into(),
            whole: false,
        }),
    );
    let at = benterm.card_of(front);
    benterm.click(&format!("shelf-card-{at}"));
    assert!(benterm.drawn("shelf-ask"));
    assert!(!benterm.drawn("shelf-ask-allow"));
    assert!(benterm.drawn("shelf-ask-deny"));
    assert!(benterm.drawn("shelf-ask-go"));
}

#[gpui::test]
fn in_a_narrow_window_the_state_of_a_card_is_never_cut(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    benterm.resize(1100.);
    let front = benterm.front();
    benterm.ask(front, whole(LONG_ASK));
    let mut waiting = vec![front];
    for name in ["first", "second", "third"] {
        let pane = benterm.spawn(name);
        benterm.ask(pane, whole("Bash: cargo test --workspace"));
        waiting.push(pane);
    }
    for pane in waiting {
        let at = benterm.card_of(pane);
        let card = benterm.bounds(&format!("shelf-card-{at}")).unwrap();
        let state = benterm
            .bounds(&format!("shelf-card-{at}-state:Needs approval"))
            .unwrap_or_else(|| panic!("the card {at} says its state"));
        assert!(inside(state, card), "{state:?} in {card:?}");
        let shelf = benterm.bounds("crew-shelf").unwrap();
        assert!(card.right() <= shelf.right(), "{card:?} on {shelf:?}");
    }
}

#[gpui::test]
fn the_cards_that_do_not_fit_are_in_a_bundle_that_opens_a_list(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    benterm.resize(1100.);
    let mut agents = Vec::new();
    for at in 0..6 {
        let pane = benterm.spawn(&format!("helper-{at}"));
        benterm.work(pane);
        agents.push(pane);
    }
    let bundle = benterm.bounds("shelf-bundle").expect("a bundle");
    let shelf = benterm.bounds("crew-shelf").unwrap();
    assert!(inside(bundle, shelf));
    let bundled = benterm.root(|root, cx| root.shelf_bundled(cx));
    assert!(!bundled.is_empty());
    assert!(benterm.drawn(&format!("shelf-bundle-label:ほか {} 件", bundled.len())));

    benterm.click("shelf-bundle");
    let list = benterm.bounds("shelf-list").expect("the list opens");
    assert!(list.top() >= shelf.bottom());
    benterm.click("shelf-list-row-0");
    assert!(!benterm.drawn("shelf-list"));
    assert_eq!(benterm.root(|root, _| root.peeked()), Some(bundled[0]));
}

#[gpui::test]
fn a_workspace_without_bots_has_the_button_of_a_new_bot(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    let shelf = benterm.bounds("crew-shelf").unwrap();
    let button = benterm
        .bounds("shelf-new-bot")
        .expect("the button of a new bot is on the shelf");
    assert!(inside(button, shelf), "{button:?} on {shelf:?}");
    assert!(benterm.drawn("shelf-new-bot-label:+ Bot"));
    assert!(benterm.root(|root, _| root.bot_form().is_none()));
    benterm.click("shelf-new-bot");
    assert!(
        benterm.root(|root, _| root.bot_form().is_some()),
        "the form of a new bot opens"
    );
}

#[gpui::test]
fn without_a_question_there_is_no_button_of_needs_you(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &["keeper"]);
    assert!(benterm.drawn("shelf-new-bot"));
    assert!(!benterm.drawn("shelf-needs-you"));
}

#[gpui::test]
fn with_questions_the_button_of_needs_you_says_how_many_and_opens_the_list(
    cx: &mut TestAppContext,
) {
    let mut benterm = open_asked(
        cx,
        SHELF,
        &[("keeper", vec![here()])],
        &[
            ("keeper", "どちらで直しますか"),
            ("keeper", "先に直しますか"),
        ],
    );
    let shelf = benterm.bounds("crew-shelf").unwrap();
    let button = benterm
        .bounds("shelf-needs-you")
        .expect("the button of Needs You is on the shelf");
    assert!(inside(button, shelf), "{button:?} on {shelf:?}");
    assert!(benterm.drawn("shelf-needs-you-label:Needs You 2"));
    assert!(!benterm.root(|root, _| root.needs_you_is_open()));
    benterm.click("shelf-needs-you");
    assert!(benterm.root(|root, _| root.needs_you_is_open()));
}

#[gpui::test]
fn with_the_cards_in_a_bundle_the_buttons_are_still_in_the_window(cx: &mut TestAppContext) {
    let mut benterm = open_asked(
        cx,
        SHELF,
        &[("keeper", vec![here()])],
        &[("keeper", "どちらで直しますか")],
    );
    benterm.resize(1100.);
    for at in 0..6 {
        let pane = benterm.spawn(&format!("helper-{at}"));
        benterm.work(pane);
    }
    let bundle = benterm.bounds("shelf-bundle").expect("a bundle");
    let shelf = benterm.bounds("crew-shelf").unwrap();
    let new_bot = benterm.bounds("shelf-new-bot").expect("+ Bot is shown");
    let needs_you = benterm
        .bounds("shelf-needs-you")
        .expect("Needs You is shown");
    let viewport = benterm.cx.update(|window, _| window.viewport_size());
    for button in [new_bot, needs_you] {
        assert!(inside(button, shelf), "{button:?} on {shelf:?}");
        assert!(button.right() <= px(1100.) && button.right() <= viewport.width);
        assert!(
            button.left() >= bundle.right(),
            "{button:?} after {bundle:?}"
        );
    }
    assert!(needs_you.left() >= new_bot.right() || new_bot.left() >= needs_you.right());
    // No card of a session or of a bot reaches under the buttons.
    let first = new_bot.left().min(needs_you.left());
    let cards = benterm.root(|root, cx| root.shelf_cards(cx)).len();
    for at in 0..cards {
        let card = benterm.bounds(&format!("shelf-card-{at}")).unwrap();
        assert!(card.right() <= first, "{card:?} under {first:?}");
    }
    for at in 0..2 {
        if let Some(card) = benterm.bounds(&format!("shelf-bot-{at}")) {
            assert!(card.right() <= first, "{card:?} under {first:?}");
        }
    }
    // The shelf is as high as without them.
    assert_eq!(shelf.size.height, px(62.));

    benterm.click("shelf-new-bot");
    assert!(benterm.root(|root, _| root.bot_form().is_some()));
}

#[gpui::test]
fn the_key_help_tells_of_the_buttons_of_the_shelf(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    benterm.cx.simulate_keystrokes("cmd-/");
    benterm.pass_time();
    assert!(benterm.drawn("key-help"));
    assert!(benterm.drawn("key-help-shelf"));
}

#[gpui::test]
fn the_empty_screen_of_needs_you_tells_of_the_buttons_of_the_shelf(cx: &mut TestAppContext) {
    use benterm_ui::{SHELF_BOTS_HINT, SHELF_NEEDS_YOU_NOTE};
    assert!(SHELF_BOTS_HINT.contains("+ Bot"), "{SHELF_BOTS_HINT}");
    assert!(
        SHELF_NEEDS_YOU_NOTE.contains("Needs You"),
        "{SHELF_NEEDS_YOU_NOTE}"
    );
    let mut benterm = open(cx, SHELF, &[]);
    benterm
        .window
        .update(&mut benterm.cx, |root, window, cx| {
            root.open_needs_you(window, cx)
        })
        .unwrap();
    assert!(benterm.drawn("needs-you-empty"));
    assert!(benterm.drawn("needs-you-shelf-note"));
    assert!(benterm.drawn("hint-bots-shelf"));
}

#[test]
fn a_bot_says_its_state_in_words_and_what_needs_the_user_stands_out() {
    use benterm_ui::crew_shelf::{BotStanding, bot_standing};
    let idle = bot_standing(false, 0, None, 0);
    assert_eq!(
        idle,
        BotStanding {
            word: "Idle".into(),
            urgent: false
        }
    );
    assert_eq!(bot_standing(true, 0, None, 0).word, "Stopped");
    let working = bot_standing(false, 0, Some(SessionState::Working), 2);
    assert_eq!(working.word, "Working · 2 workers");
    assert!(!working.urgent);
    assert_eq!(
        bot_standing(false, 0, Some(SessionState::Working), 1).word,
        "Working · 1 worker"
    );
    let asks = bot_standing(
        false,
        0,
        Some(SessionState::Waiting(WaitReason::Permission)),
        0,
    );
    assert_eq!(
        asks,
        BotStanding {
            word: "Needs approval".into(),
            urgent: true
        }
    );
    let failed = bot_standing(false, 0, Some(SessionState::Error), 0);
    assert_eq!(
        failed,
        BotStanding {
            word: "Error".into(),
            urgent: true
        }
    );
    // A question of Needs You is a wait for the user too.
    let needs = bot_standing(false, 3, Some(SessionState::Idle), 0);
    assert_eq!(
        needs,
        BotStanding {
            word: "Needs You 3".into(),
            urgent: true
        }
    );
}

/// The card of the agent in the peek is marked as the one open, and a
/// second press on it closes the peek and gives the keyboard back to the
/// pane it was taken from.
#[gpui::test]
fn a_second_press_on_the_card_in_the_peek_closes_it(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    let front = benterm.front();
    let behind = benterm.spawn("helper");
    let at = benterm.card_of(behind);
    assert!(!benterm.drawn(&format!("shelf-card-{at}-peeked")));

    benterm.click(&format!("shelf-card-{at}"));
    assert_eq!(benterm.root(|root, _| root.peeked()), Some(behind));
    assert!(benterm.drawn(&format!("shelf-card-{at}-peeked")));

    benterm.click(&format!("shelf-card-{at}"));
    assert_eq!(benterm.root(|root, _| root.peeked()), None);
    assert!(!benterm.drawn(&format!("shelf-card-{at}-peeked")));
    assert_eq!(benterm.front(), front);
    let handle = benterm.root(|root, cx| root.terminal(cx).read(cx).focus_handle().clone());
    assert!(benterm.cx.update(|window, _| handle.is_focused(window)));
}

/// With one agent in the peek, the card of another switches the peek to
/// it, as before.
#[gpui::test]
fn the_card_of_another_agent_switches_the_peek_to_it(cx: &mut TestAppContext) {
    let mut benterm = open(cx, SHELF, &[]);
    let first = benterm.spawn("first");
    let second = benterm.spawn("second");
    let at = benterm.card_of(first);
    benterm.click(&format!("shelf-card-{at}"));
    assert_eq!(benterm.root(|root, _| root.peeked()), Some(first));

    let at = benterm.card_of(second);
    benterm.click(&format!("shelf-card-{at}"));
    assert_eq!(benterm.root(|root, _| root.peeked()), Some(second));
}
