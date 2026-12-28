//! An issue written down from outside the Issues tab: from the line of
//! the window or from `benterm issue add`. It has a title and maybe a
//! description, and nothing else: no priority, no parent and no blocker,
//! so it waits in the Inbox for the user to look at it. The title and
//! the description are checked as the form of an issue checks them, and
//! they may not be longer than the limits here.

use std::fmt;

use crate::local_issue_store::NewLocalIssue;

/// The most characters of a title.
pub const CAPTURED_TITLE_LIMIT: usize = 500;
/// The most bytes of a description.
pub const CAPTURED_DESCRIPTION_LIMIT: usize = 64 << 10;

/// Why a title or a description is not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureProblem {
    NoTitle,
    /// The title has a line break.
    TitleLines,
    TitleTooLong,
    DescriptionTooLong,
}

impl CaptureProblem {
    /// What the window says of it.
    pub fn japanese(self) -> String {
        match self {
            Self::NoTitle => "タイトルを入力してください。".to_owned(),
            Self::TitleLines => "タイトルは 1 行で書いてください。".to_owned(),
            Self::TitleTooLong => {
                format!("タイトルは {CAPTURED_TITLE_LIMIT} 文字までにしてください。")
            }
            Self::DescriptionTooLong => {
                format!("説明は {CAPTURED_DESCRIPTION_LIMIT} バイトまでにしてください。")
            }
        }
    }
}

impl fmt::Display for CaptureProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoTitle => f.write_str("an issue needs a title"),
            Self::TitleLines => f.write_str("the title of an issue is one line"),
            Self::TitleTooLong => write!(
                f,
                "the title of an issue is at most {CAPTURED_TITLE_LIMIT} characters"
            ),
            Self::DescriptionTooLong => write!(
                f,
                "the body of an issue is at most {CAPTURED_DESCRIPTION_LIMIT} bytes"
            ),
        }
    }
}

impl std::error::Error for CaptureProblem {}

/// The issue to make of `title` and `description`, each without the
/// blanks at its ends. An empty description is none.
pub fn captured_issue(
    title: &str,
    description: Option<&str>,
) -> Result<NewLocalIssue, CaptureProblem> {
    let title = title.trim();
    if title.is_empty() {
        return Err(CaptureProblem::NoTitle);
    }
    if title.contains(['\n', '\r']) {
        return Err(CaptureProblem::TitleLines);
    }
    if title.chars().count() > CAPTURED_TITLE_LIMIT {
        return Err(CaptureProblem::TitleTooLong);
    }
    let description = description
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned);
    if description
        .as_ref()
        .is_some_and(|text| text.len() > CAPTURED_DESCRIPTION_LIMIT)
    {
        return Err(CaptureProblem::DescriptionTooLong);
    }
    Ok(NewLocalIssue {
        title: title.to_owned(),
        description,
        ..NewLocalIssue::default()
    })
}
