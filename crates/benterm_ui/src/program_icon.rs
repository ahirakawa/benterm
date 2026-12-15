//! Which icon stands for the program in front of a pane, in its tab and
//! in its header.

/// The name of the command of Antigravity, which tells its icon also
/// before the agent is recognised.
const ANTIGRAVITY: &str = "agy";

/// The names the shells are called by.
const SHELLS: &[&str] = &[
    "sh", "bash", "zsh", "fish", "dash", "ksh", "tcsh", "csh", "nu",
];

/// Whether `name` is the name of a shell.
pub(crate) fn is_shell(name: &str) -> bool {
    SHELLS.contains(&name)
}

/// The kinds of program a pane's icon tells apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgramIcon {
    ClaudeCode,
    Codex,
    Antigravity,
    Shell,
    /// Any other program, and a browser.
    Other,
}

impl ProgramIcon {
    /// The icon of a pane whose agent is `agent`, the id of its
    /// definition if one is recognised, and whose program in front is
    /// called `front`, if that has been read.
    pub fn of(agent: Option<&str>, front: Option<&str>) -> Self {
        match (agent, front) {
            (Some("claude"), _) => Self::ClaudeCode,
            (Some("codex"), _) => Self::Codex,
            (Some("antigravity"), _) => Self::Antigravity,
            (Some(_), _) => Self::Other,
            // Not read yet: the pane runs the shell it started with.
            (None, None) => Self::Shell,
            (None, Some(name)) if SHELLS.contains(&name) => Self::Shell,
            (None, Some(ANTIGRAVITY)) => Self::Antigravity,
            (None, Some(_)) => Self::Other,
        }
    }

    /// The name of the kind in debug selectors.
    pub fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::Shell => "shell",
            Self::Other => "program",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ProgramIcon;

    #[test]
    fn an_agent_has_its_own_icon_whatever_runs_it() {
        assert_eq!(
            ProgramIcon::of(Some("claude"), Some("node")),
            ProgramIcon::ClaudeCode
        );
        assert_eq!(
            ProgramIcon::of(Some("claude"), None),
            ProgramIcon::ClaudeCode
        );
        assert_eq!(
            ProgramIcon::of(Some("codex"), Some("codex")),
            ProgramIcon::Codex
        );
        for front in [Some("agy"), Some("sh"), None] {
            assert_eq!(
                ProgramIcon::of(Some("antigravity"), front),
                ProgramIcon::Antigravity
            );
        }
    }

    #[test]
    fn a_shell_has_the_shell_icon_and_any_other_program_the_common_one() {
        for shell in ["zsh", "bash", "sh", "fish", "dash", "ksh", "tcsh", "nu"] {
            assert_eq!(
                ProgramIcon::of(None, Some(shell)),
                ProgramIcon::Shell,
                "{shell}"
            );
        }
        // Before the program in front is read, the pane runs the shell
        // it started with.
        assert_eq!(ProgramIcon::of(None, None), ProgramIcon::Shell);
        for other in ["vim", "sleep", "node", "zshrc", "git"] {
            assert_eq!(
                ProgramIcon::of(None, Some(other)),
                ProgramIcon::Other,
                "{other}"
            );
        }
        assert_eq!(ProgramIcon::of(None, Some("agy")), ProgramIcon::Antigravity);
        // An agent of a kind that is not built in.
        assert_eq!(
            ProgramIcon::of(Some("aider"), Some("zsh")),
            ProgramIcon::Other
        );
    }
}
