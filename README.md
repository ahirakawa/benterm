# Benterm

[日本語](README.ja.md)

A personal macOS terminal for running Claude Code and Codex side by side.

- Panes, tabs and workspaces, saved and restored across restarts.
- Each pane shows whether its agent (Claude Code, Codex, Antigravity, OpenCode or Pi) is working, waiting for you, or done.
- Under the tabs, each agent of the open workspace has a card. An agent of another workspace is in `ほか N 件` at the end of the cards, only while it waits for you or stopped on an error.
- At the left of the window, each workspace in use has a round mark. While an agent of any workspace waits for you or stopped on an error, a thin colored line is drawn around the window.
- A program that tells how far its work is (OSC 7501 `progress`) has the percent on its tab. With `crew_shelf = false` in `[ui]` of the settings, the sidebar lists the agents, and the row has the percent too, with the parts the program reports under their own ids listed under it.
- An agent can start other agents and hand them work with the `benterm` command. After a restart, a child shown in a tab is the child of its parent again, and the parent is told which children the restart stopped.
- A task gets its own git branch, worktree and workspace.

## Build

You need macOS, Git, and Rust 1.99 or newer from [rustup](https://rustup.rs).

```sh
git clone https://github.com/ahirakawa/benterm.git
cd benterm
```

With full Xcode and its Metal Toolchain:

```sh
cargo xtask bundle
```

With only the Command Line Tools (`xcode-select --install`):

```sh
cargo xtask bundle --runtime-shaders
```

The app is built at `target/release/Benterm.app` and signed ad hoc. An app built on the Mac it runs on opens without a warning.

## Install

```sh
cp -R target/release/Benterm.app /Applications/
open /Applications/Benterm.app
/Applications/Benterm.app/Contents/MacOS/benterm setup install
```

`setup install` adds hooks to `~/.claude/settings.json`, `~/.codex/hooks.json` and, for Antigravity (`agy`), `~/.gemini/config/hooks.json` so that Benterm learns the agents' states sooner, links `~/.local/bin/benterm` to the app, and links the `benterm` skill for Claude Code and Codex. It shows the changes and asks before writing, and keeps a copy of each file it changes. Codex runs the new hooks only after you review them with `/hooks`. `benterm setup status` checks the setup, and `benterm setup uninstall` takes it out again.

## First task

1. In a pane, `cd` to a folder of a git repository and press ⌘⇧N for New Task. While there is no task, the Progress board (⌘⇧B) has a New Task button too. When the folder is not a repository, the form says so under Repository.
2. Type a name in Task. Its blanks become `-` in the name of the branch.
3. Under Role, choose Claude Code, Codex or Antigravity with ← →. They need no role, only `claude`, `codex` or `agy` on the `PATH`. A role in `~/.config/benterm/roles` adds instructions of its own, and the form then opens with the first role chosen.
4. Write in Work what the agent is to do, and press ⌘↩.

The task gets a branch and a worktree of its own, and the agent starts in a new workspace with Work as its first message.

## Update

```sh
git pull
cargo xtask install
```

`cargo xtask install` builds the app and puts it in /Applications in place of the old one. Add `--runtime-shaders` if you built with it. Benterm may be running meanwhile: quit it with ⌘Q and open it again for the new version. The setup points into the app, so it needs no new `setup install`.

## Keys

| Key | Action |
|---|---|
| ⌘D / ⌘⇧D | Split the pane right / down |
| ⌘⌥ + arrow | Move to the pane in that direction |
| ⌃⌘ + arrow | Resize the pane |
| ⌘⇧↩ | Zoom the pane |
| ⌃⌘= | Give the panes of the tab equal sizes |
| ⌘⇧T | Reopen the pane or tab closed last |
| ⌘⇧B | Progress board |
| ⌘⇧N | New task |
| ⌘⇧F | Search the terminals of all panes, their scrollback too |
| ⌘/ | The keys |
| ⌘, | The settings in use |
| ⌘C on part of an agent's answer | Copy it as the agent wrote it, without the line breaks of the screen's wrapping |
| ↑ ↓, ↩, ⌘↩ in a report | Move between the choices, choose one, send the answers |

An icon left of the name of a tab and at the left end of a pane's header tells Claude Code, Codex, Antigravity, a shell and any other program apart: a mark on a square of the kind's color. The colors are those of `[colors.program]` in the settings. The header at the top of each pane has buttons that split the pane right or down, zoom it and close it. A header too narrow for all four shows those that fit, and the close button is the last to go. Dragging the name in a header onto another pane of the same tab moves the pane to the side of it nearest the pointer, which is highlighted while dragging. `pane_header = false` under `[ui]` in the settings hides the header. With more than one pane on view, the panes without the focus are slightly dimmed, so the pane that takes the keys stands out; `unfocused_pane_dim` under `[ui]` sets how much, from 0 (off) to 1, and is 0.2 by default.

Resting the pointer on a tab for half a second lists its panes under it, also when it has only one: the program, its directory and the state of the agent in it. Clicking a row selects the tab and gives that pane the keyboard. The list does not take the keyboard and goes away when the pointer leaves it and the tab.

`benterm theme import FILE` prints a Ghostty theme or an iTerm2 `.itermcolors` preset as the `[palette]` and `[colors.terminal]` tables of the settings, to put in the settings file in place of its own. What the file has and the settings cannot hold is named on standard error.

The `[keys]` section of the settings binds keys to the commands of the command palette (⌘K), by the names the palette shows, as `"cmd-alt-d" = "Pane: Split Down"`; `""` takes a key away. A key needs `cmd`, `ctrl` or `alt` held: a character, Enter, Tab, Space or Backspace alone types into the terminal, and a line that binds one, or whose key does not read, is skipped and named in the bar. A key that the app binds to another command runs the one in the settings, and the bar at the top of the window says so. A saved change applies at once, and `benterm keys` prints the keys in effect.

## Files

- Settings: `~/.config/benterm/config.toml` (every key is optional; see `crates/benterm_config/examples/config.toml`).
- Session, scrollback, tasks and agent history: `~/Library/Application Support/benterm`.

Run `benterm --help` for the commands.

## Security

See [SECURITY.md](SECURITY.md) for what Benterm trusts and how to report a vulnerability.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option.
