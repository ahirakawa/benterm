//! The hints of the empty screens, which tell what can be done there,
//! and which of them the user hid. The hints file keeps them by their
//! names.

use std::collections::BTreeSet;

/// A hint of an empty screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Hint {
    /// In Needs You: how to make a bot.
    Bots,
    /// On the progress board: how to start agents.
    Agents,
    /// On the Issues tab: how to make an issue from what comes to mind.
    Issues,
}

impl Hint {
    /// Every hint.
    pub const ALL: [Self; 3] = [Self::Bots, Self::Agents, Self::Issues];

    /// The name the hints file keeps the hint by.
    pub fn name(self) -> &'static str {
        match self {
            Self::Bots => "bots",
            Self::Agents => "agents",
            Self::Issues => "issues",
        }
    }

    /// The hint of `name`, if this build has one of that name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|hint| hint.name() == name)
    }
}

/// The hints the user hid.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HiddenHints(BTreeSet<Hint>);

impl HiddenHints {
    /// The hints of `names`. A name this build does not know is passed
    /// over.
    pub fn from_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        Self(names.into_iter().filter_map(Hint::from_name).collect())
    }

    /// The names of the hidden hints, in the order of [`Hint::ALL`].
    pub fn names(&self) -> Vec<String> {
        self.0.iter().map(|hint| hint.name().to_owned()).collect()
    }

    /// The hidden hints, in the order of [`Hint::ALL`].
    pub fn hidden(&self) -> Vec<Hint> {
        self.0.iter().copied().collect()
    }

    pub fn is_hidden(&self, hint: Hint) -> bool {
        self.0.contains(&hint)
    }

    pub fn hide(&mut self, hint: Hint) {
        self.0.insert(hint);
    }

    pub fn show(&mut self, hint: Hint) {
        self.0.remove(&hint);
    }
}
