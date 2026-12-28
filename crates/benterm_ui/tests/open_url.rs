//! A `benterm://open?path=...` URL opens the folder in a new workspace,
//! whose shell starts as that of any new workspace. Any other URL opens
//! nothing and says why.

use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use benterm_layout::{PaneId, WorkspaceId};
use benterm_terminal::PtyConfig;
use benterm_ui::settings::ConfigFeed;
use benterm_ui::toast::ToastKind;
use benterm_ui::{BentermWindow, StartedTerminal, TerminalView, bind_keys, ipc};
use gpui::{App, Entity, TestAppContext, VisualTestContext, WindowHandle};

const TIMEOUT: Duration = Duration::from_secs(10);

/// Every pane says where it is and whether a URL is in its environment,
/// then waits with the terminal's echo on, so that anything typed into it
/// would show.
const SCRIPT: &str = r#"printf 'cwd=%s\n' "$PWD"; if env | grep -q 'benterm:'; then echo url-in-env; else echo env-clean; fi; sleep 100"#;

struct Benterm {
    window: WindowHandle<BentermWindow>,
    cx: VisualTestContext,
}

fn open(cx: &mut TestAppContext) -> Benterm {
    cx.executor().allow_parking();
    cx.update(bind_keys);
    let start: ipc::StartTerminal = Rc::new(StartedTerminal::spawn);
    let window = cx
        .update(|cx| {
            ipc::open_window(
                PtyConfig::command("/bin/sh", ["-c", SCRIPT]),
                start,
                None,
                ConfigFeed::defaults(),
                cx,
            )
        })
        .unwrap();
    let cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    Benterm { window, cx }
}

/// The URL that asks to open `path`, percent-encoded as Shortcuts and
/// `open` send it.
fn url_for(path: &Path) -> String {
    let mut encoded = String::new();
    for byte in path.to_str().unwrap().bytes() {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    format!("benterm://open?path={encoded}")
}

impl Benterm {
    fn root<T>(&mut self, read: impl FnOnce(&BentermWindow, &App) -> T) -> T {
        self.window.read_with(&self.cx, read).unwrap()
    }

    fn open_url(&mut self, url: &str) {
        self.window
            .update(&mut self.cx, |root, window, cx| {
                root.open_url(url, window, cx)
            })
            .unwrap();
        self.cx.run_until_parked();
    }

    fn workspaces(&mut self) -> Vec<WorkspaceId> {
        self.root(|root, _| root.workspaces())
    }

    fn selected_workspace(&mut self) -> WorkspaceId {
        self.root(|root, _| root.selected_workspace())
    }

    fn focused(&mut self) -> PaneId {
        self.root(|root, cx| root.grid(cx).read(cx).focused())
    }

    fn terminal(&mut self, pane: PaneId) -> Entity<TerminalView> {
        self.root(|root, cx| {
            for workspace in root.workspaces() {
                let tabs = root.workspace_tabs(workspace).unwrap().read(cx);
                for tab in tabs.tabs() {
                    if let Some(view) = tabs.grid(tab).unwrap().read(cx).terminal(pane) {
                        return view.clone();
                    }
                }
            }
            panic!("there is no pane {pane}")
        })
    }

    fn text(&mut self, pane: PaneId) -> String {
        let view = self.terminal(pane);
        view.read_with(&self.cx, |view, _| view.text(None))
    }

    /// The text of `pane` once its shell has said all it says.
    fn settled_text(&mut self, pane: PaneId) -> String {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            self.cx.run_until_parked();
            let text = self.text(pane);
            if text.contains("env-clean") || text.contains("url-in-env") {
                // Give anything typed after the start the time to show.
                std::thread::sleep(Duration::from_millis(200));
                self.cx.run_until_parked();
                return self.text(pane);
            }
            assert!(Instant::now() < deadline, "the pane said nothing: {text:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[gpui::test]
fn a_url_opens_the_folder_in_a_new_selected_workspace(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();

    benterm.open_url(&url_for(&path));

    let workspaces = benterm.workspaces();
    assert_eq!(workspaces.len(), 2);
    assert_eq!(benterm.selected_workspace(), workspaces[1]);
    let pane = benterm.focused();
    let text = benterm.settled_text(pane);
    assert!(
        text.contains(&format!("cwd={}", path.display())),
        "{text:?}"
    );
    assert!(benterm.root(|root, cx| root.shown_toasts(cx)).is_empty());
}

#[gpui::test]
fn no_part_of_the_url_is_typed_into_or_given_to_the_shell(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let first = benterm.focused();
    let dir = tempfile::tempdir().unwrap();
    // Typed into a shell, the name would print the word put together.
    let path = dir
        .path()
        .canonicalize()
        .unwrap()
        .join("x;printf 'IN''JECTED';");
    std::fs::create_dir(&path).unwrap();

    // Refused, with what would run if it were typed.
    benterm.open_url(&format!(
        "{}&command=printf%20IN%27%27JECTED%0A",
        url_for(&path)
    ));
    assert_eq!(benterm.workspaces().len(), 1);
    // Opened.
    benterm.open_url(&url_for(&path));
    assert_eq!(benterm.workspaces().len(), 2);

    let opened = benterm.focused();
    for pane in [first, opened] {
        let text = benterm.settled_text(pane);
        assert!(text.contains("env-clean"), "{text:?}");
        for typed in ["INJECTED", "benterm:", "path=", "%2F", "command"] {
            assert!(!text.contains(typed), "{typed:?} in {text:?}");
        }
    }
}

#[gpui::test]
fn a_url_that_is_refused_opens_nothing_and_says_why(cx: &mut TestAppContext) {
    let mut benterm = open(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    let file = path.join("file.txt");
    std::fs::write(&file, "text").unwrap();
    std::fs::create_dir(path.join("inner")).unwrap();
    let selected = benterm.selected_workspace();

    let refused = [
        "benterm://open?path=relative/folder".to_string(),
        url_for(&path.join("missing")),
        url_for(&file),
        url_for(&path.join("inner/..")),
        url_for(&path).replacen("//open", "//run", 1),
        format!("{}&text=ls", url_for(&path)),
    ];
    let mut said = None;
    for url in &refused {
        benterm.open_url(url);
        assert_eq!(benterm.workspaces().len(), 1, "{url}");
        assert_eq!(benterm.selected_workspace(), selected, "{url}");
        let toasts = benterm.root(|root, cx| root.shown_toasts(cx));
        let last = toasts
            .last()
            .unwrap_or_else(|| panic!("{url} said nothing"))
            .clone();
        assert_eq!(last.kind, ToastKind::Error, "{url}");
        assert_eq!(last.title, benterm_ui::toast::REFUSED_URL, "{url}");
        assert!(
            last.body.as_deref().is_some_and(|body| !body.is_empty()),
            "{url}: {last:?}"
        );
        // A newer refusal takes the place of the one before.
        assert_eq!(toasts.len(), 1, "{toasts:?}");
        assert_ne!(last.body, said, "{url}");
        said = last.body.clone();
    }
}
