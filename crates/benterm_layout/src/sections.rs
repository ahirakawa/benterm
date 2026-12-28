//! The sections of the sidebar, which fold to their headings, and which
//! of them are folded. The session file keeps them by their names.

use std::collections::BTreeSet;

/// A section of the sidebar, from top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SidebarSection {
    Workspaces,
    Bots,
    Sessions,
}

impl SidebarSection {
    /// Every section, from top to bottom.
    pub const ALL: [Self; 3] = [Self::Workspaces, Self::Bots, Self::Sessions];

    /// The name the session file keeps the section by.
    pub fn name(self) -> &'static str {
        match self {
            Self::Workspaces => "workspaces",
            Self::Bots => "bots",
            Self::Sessions => "sessions",
        }
    }

    /// The section of `name`, if this build has one of that name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|section| section.name() == name)
    }
}

/// The sections that are folded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FoldedSections(BTreeSet<SidebarSection>);

impl FoldedSections {
    /// The sections of `names`. A name this build does not know is
    /// passed over.
    pub fn from_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        Self(
            names
                .into_iter()
                .filter_map(SidebarSection::from_name)
                .collect(),
        )
    }

    /// The names of the folded sections, from top to bottom.
    pub fn names(&self) -> Vec<String> {
        self.0
            .iter()
            .map(|section| section.name().to_owned())
            .collect()
    }

    pub fn is_folded(&self, section: SidebarSection) -> bool {
        self.0.contains(&section)
    }

    pub fn set(&mut self, section: SidebarSection, folded: bool) {
        if folded {
            self.0.insert(section);
        } else {
            self.0.remove(&section);
        }
    }

    pub fn toggle(&mut self, section: SidebarSection) {
        let folded = self.is_folded(section);
        self.set(section, !folded);
    }
}
