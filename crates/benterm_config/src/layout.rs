//! `[[layouts]]`: the panes a new workspace starts with, and what runs in
//! each of them.
//!
//! A pane holds a role, a shell or a browser and nothing else: the file
//! cannot name a command, so a file that someone else changed cannot run
//! one when a layout is opened.

use crate::read::{Problem, Reader, Warning};
use crate::role::Role;
use toml::{Table, Value};

/// A layout of the config file.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub name: String,
    pub tree: LayoutTree,
}

/// Where the second part of a split is, seen from the first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutSplit {
    Right,
    Down,
}

/// The panes of a layout.
#[derive(Clone, Debug, PartialEq)]
pub enum LayoutTree {
    Pane(LayoutPane),
    Split {
        split: LayoutSplit,
        /// The share of the space `first` gets, between 0 and 1.
        ratio: f64,
        first: Box<LayoutTree>,
        second: Box<LayoutTree>,
    },
}

/// What a pane of a layout runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutPane {
    /// The agent of the role with this name.
    Role(String),
    /// What every new pane runs.
    Shell,
    /// A browser at this `http` or `https` address.
    Browser(String),
}

impl Layout {
    /// What its panes run, from top left to bottom right in tree order.
    pub fn panes(&self) -> Vec<&LayoutPane> {
        let mut panes = Vec::new();
        self.tree.collect(&mut panes);
        panes
    }

    /// The name of the role of its first pane with one.
    pub fn first_role(&self) -> Option<&str> {
        self.panes().into_iter().find_map(|pane| match pane {
            LayoutPane::Role(name) => Some(name.as_str()),
            _ => None,
        })
    }
}

impl LayoutTree {
    fn collect<'a>(&'a self, panes: &mut Vec<&'a LayoutPane>) {
        match self {
            LayoutTree::Pane(pane) => panes.push(pane),
            LayoutTree::Split { first, second, .. } => {
                first.collect(panes);
                second.collect(panes);
            }
        }
    }
}

/// The layouts whose roles are all among `roles`, and a warning for each
/// of the others, which are left out.
pub fn usable_layouts(layouts: &[Layout], roles: &[Role]) -> (Vec<Layout>, Vec<Warning>) {
    let mut usable = Vec::new();
    let mut warnings = Vec::new();
    for layout in layouts {
        let missing = layout.panes().into_iter().find_map(|pane| match pane {
            LayoutPane::Role(name) if !roles.iter().any(|role| &role.name == name) => Some(name),
            _ => None,
        });
        match missing {
            Some(name) => warnings.push(Warning {
                key: format!("layouts.{}", layout.name),
                problem: Problem::InvalidLayout(format!("there is no role {name:?}")),
            }),
            None => usable.push(layout.clone()),
        }
    }
    (usable, warnings)
}

/// The keys of a split.
const SPLIT_KEYS: [&str; 4] = ["split", "ratio", "first", "second"];
/// The keys of a pane, each of which is a pane alone.
const PANE_KEYS: [&str; 3] = ["role", "shell", "browser"];

/// The layouts of `[[layouts]]` in `root`. A layout with a mistake is
/// left out with a warning, and the others stay.
pub(crate) fn read(r: &mut Reader, root: Option<&Table>) -> Vec<Layout> {
    let Some(value) = root.and_then(|root| root.get("layouts")) else {
        return Vec::new();
    };
    let Value::Array(items) = value else {
        let expected = "a list of tables";
        r.warn("", "layouts", Problem::WrongType { expected });
        return Vec::new();
    };
    let mut layouts: Vec<Layout> = Vec::new();
    for (at, item) in items.iter().enumerate() {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty());
        let key = match name {
            Some(name) => format!("layouts.{name}"),
            None => format!("layouts[{}]", at + 1),
        };
        let read = match (item, name) {
            (Value::Table(_), None) => Err("a layout needs a name".to_owned()),
            (Value::Table(_), Some(name)) if layouts.iter().any(|l| l.name == name) => {
                Err(format!("another layout is named {name:?}"))
            }
            (Value::Table(table), Some(name)) => {
                let mut table = table.clone();
                table.remove("name");
                tree(&table).map(|tree| Layout {
                    name: name.to_owned(),
                    tree,
                })
            }
            _ => Err("a layout is a table".to_owned()),
        };
        match read {
            Ok(layout) => layouts.push(layout),
            Err(reason) => r.warnings.push(Warning {
                key,
                problem: Problem::InvalidLayout(reason),
            }),
        }
    }
    layouts
}

fn tree(table: &Table) -> Result<LayoutTree, String> {
    if table.contains_key("split") {
        return split(table);
    }
    if let Some(key) = table.keys().find(|key| !PANE_KEYS.contains(&key.as_str())) {
        return Err(format!(
            "a pane runs a role, a shell or a browser and nothing else; {key:?} is not one of them"
        ));
    }
    let mut keys = table.iter();
    let (Some((key, value)), None) = (keys.next(), keys.next()) else {
        return Err(if table.is_empty() {
            "a pane needs a role, a shell or a browser".to_owned()
        } else {
            "a pane holds only one of role, shell and browser".to_owned()
        });
    };
    let pane = match (key.as_str(), value) {
        ("role", Value::String(name)) if !name.trim().is_empty() => {
            LayoutPane::Role(name.trim().to_owned())
        }
        ("role", _) => return Err("role must be the name of a role".to_owned()),
        ("shell", Value::Boolean(true)) => LayoutPane::Shell,
        ("shell", _) => {
            return Err(
                "shell must be true: a pane runs a role, a shell or a browser and nothing else"
                    .to_owned(),
            );
        }
        ("browser", Value::String(url)) if is_web_address(url) => {
            LayoutPane::Browser(url.trim().to_owned())
        }
        ("browser", _) => {
            return Err("browser must be an address that starts with http:// or https://".into());
        }
        _ => unreachable!("the keys were checked"),
    };
    Ok(LayoutTree::Pane(pane))
}

fn split(table: &Table) -> Result<LayoutTree, String> {
    if let Some(key) = table.keys().find(|key| !SPLIT_KEYS.contains(&key.as_str())) {
        return Err(format!(
            "a split has split, ratio, first and second, and nothing else; {key:?} is not one of them"
        ));
    }
    let split = match table.get("split") {
        Some(Value::String(s)) if s == "right" => LayoutSplit::Right,
        Some(Value::String(s)) if s == "down" => LayoutSplit::Down,
        _ => return Err("split must be \"right\" or \"down\"".to_owned()),
    };
    let ratio = match table.get("ratio") {
        None => 0.5,
        Some(Value::Float(f)) if *f > 0.0 && *f < 1.0 => *f,
        Some(_) => return Err("ratio must be a number between 0 and 1, both left out".to_owned()),
    };
    let side = |key: &str| match table.get(key) {
        Some(Value::Table(side)) => tree(side).map(Box::new),
        _ => Err(format!("a split needs {key} as a table")),
    };
    Ok(LayoutTree::Split {
        split,
        ratio,
        first: side("first")?,
        second: side("second")?,
    })
}

/// Whether `url` is an `http` or `https` address with a host.
fn is_web_address(url: &str) -> bool {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    let rest = ["http://", "https://"]
        .into_iter()
        .find_map(|scheme| lower.strip_prefix(scheme));
    rest.is_some_and(|rest| {
        !rest.is_empty() && !rest.starts_with('/') && !rest.chars().any(char::is_whitespace)
    })
}
