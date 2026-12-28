//! The issue of GitHub a local issue points at: its repository
//! (`owner/name`) and its number. The local issue stays the one that
//! counts; nothing of the two is kept the same, and nothing is written
//! to GitHub.
//!
//! The file keeps it as `"github": {"repository": "owner/name",
//! "number": 12}` on the issue.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::issue_capture::CAPTURED_TITLE_LIMIT;
use crate::local_issue_store::NewLocalIssue;

/// The most bytes of the body of an issue of GitHub that are copied
/// into a local issue. A longer body is cut.
pub const IMPORTED_BODY_LIMIT: usize = 16 << 10;

/// An issue of GitHub, by its repository and its number.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "WrittenLink", into = "WrittenLink")]
pub struct GithubLink {
    pub owner: String,
    pub name: String,
    pub number: u64,
}

/// The link as the file has it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenLink {
    repository: String,
    number: u64,
}

impl TryFrom<WrittenLink> for GithubLink {
    type Error = String;

    fn try_from(written: WrittenLink) -> Result<Self, Self::Error> {
        let (owner, name) = written
            .repository
            .split_once('/')
            .ok_or_else(|| format!("{:?} is not owner/name", written.repository))?;
        GithubLink::new(owner, name, written.number).map_err(|_| {
            format!(
                "{}#{} is no issue of GitHub",
                written.repository, written.number
            )
        })
    }
}

impl From<GithubLink> for WrittenLink {
    fn from(link: GithubLink) -> Self {
        Self {
            repository: link.repository(),
            number: link.number,
        }
    }
}

/// Whether `owner` may be the name of an owner on GitHub.
fn owner_name(owner: &str) -> bool {
    (1..=39).contains(&owner.len())
        && owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Whether `name` may be the name of a repository on GitHub.
fn repository_name(name: &str) -> bool {
    (1..=100).contains(&name.len())
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

impl GithubLink {
    /// The issue `number` of `owner/name`, when each may be one of GitHub.
    pub fn new(owner: &str, name: &str, number: u64) -> Result<Self, LinkProblem> {
        if !owner_name(owner) || !repository_name(name) || number == 0 {
            return Err(LinkProblem::Unreadable);
        }
        Ok(Self {
            owner: owner.to_owned(),
            name: name.to_owned(),
            number,
        })
    }

    /// `owner/name`.
    pub fn repository(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    /// The page of the issue on GitHub.
    pub fn url(&self) -> String {
        format!(
            "https://github.com/{}/{}/issues/{}",
            self.owner, self.name, self.number
        )
    }

    /// How a pull request of the repository `own` (`owner/name`) names
    /// the issue: `#12` of its own repository, and `owner/name#12` of
    /// another one.
    pub fn reference(&self, own: Option<&str>) -> String {
        let same = own.is_some_and(|own| own.eq_ignore_ascii_case(&self.repository()));
        if same {
            format!("#{}", self.number)
        } else {
            self.to_string()
        }
    }
}

impl fmt::Display for GithubLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}#{}", self.owner, self.name, self.number)
    }
}

/// Why what was put in is no issue of GitHub.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkProblem {
    Empty,
    /// A number alone, of a repository that has no GitHub.
    NoRepository,
    /// The page of a pull request.
    PullRequest,
    Unreadable,
}

impl LinkProblem {
    /// What the window says of it.
    pub fn japanese(self) -> String {
        match self {
            Self::Empty => "GitHub の Issue の番号か URL を入れてください。".to_owned(),
            Self::NoRepository => "このリポジトリには GitHub の remote がないので、\
                 番号だけでは Issue を決められません。owner/name#12 の形か URL で入れてください。"
                .to_owned(),
            Self::PullRequest => {
                "PR の URL です。紐づけられるのは Issue だけなので、Issue の番号か URL を入れてください。"
                    .to_owned()
            }
            Self::Unreadable => "GitHub の Issue として読めませんでした。12、owner/name#12、\
                 https://github.com/owner/name/issues/12 のどれかの形で入れてください。"
                .to_owned(),
        }
    }
}

impl fmt::Display for LinkProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "no issue was given",
            Self::NoRepository => "a number alone needs a repository on GitHub",
            Self::PullRequest => "that is a pull request, not an issue",
            Self::Unreadable => "that is no issue of GitHub",
        })
    }
}

impl std::error::Error for LinkProblem {}

/// A number of an issue: digits alone, and not 0.
fn number_of(text: &str) -> Result<u64, LinkProblem> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(LinkProblem::Unreadable);
    }
    match text.parse() {
        Ok(0) | Err(_) => Err(LinkProblem::Unreadable),
        Ok(number) => Ok(number),
    }
}

/// The issue of GitHub `text` names: `12` or `#12` of `own`, the
/// repository (`owner/name`) of the local issue on GitHub,
/// `owner/name#12`, or the page of the issue.
pub fn parse_github_link(text: &str, own: Option<&str>) -> Result<GithubLink, LinkProblem> {
    let text = text.trim();
    if text.is_empty() {
        return Err(LinkProblem::Empty);
    }
    let bare = text.strip_prefix('#').unwrap_or(text);
    if !bare.is_empty() && bare.bytes().all(|b| b.is_ascii_digit()) {
        let number = number_of(bare)?;
        let own = own.ok_or(LinkProblem::NoRepository)?;
        let (owner, name) = own.split_once('/').ok_or(LinkProblem::NoRepository)?;
        return GithubLink::new(owner, name, number);
    }
    let page = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
        .unwrap_or(text);
    let page = page.strip_prefix("www.").unwrap_or(page);
    if let Some(path) = page.strip_prefix("github.com/") {
        let path = path.split(['?', '#']).next().unwrap_or_default();
        let path = path.strip_suffix('/').unwrap_or(path);
        return match path.split('/').collect::<Vec<_>>().as_slice() {
            [owner, name, "issues", number] => GithubLink::new(owner, name, number_of(number)?),
            [_, _, "pull", _] => Err(LinkProblem::PullRequest),
            _ => Err(LinkProblem::Unreadable),
        };
    }
    let (repository, number) = text.split_once('#').ok_or(LinkProblem::Unreadable)?;
    let (owner, name) = repository.split_once('/').ok_or(LinkProblem::Unreadable)?;
    GithubLink::new(owner, name, number_of(number)?)
}

/// What a pull request of the repository `own` (`owner/name`) writes in
/// its body to close the issue `link`.
pub fn closes_line(link: &GithubLink, own: Option<&str>) -> String {
    format!("Closes {}", link.reference(own))
}

/// `text` on one line, without the characters that set the direction of
/// the text.
fn one_line(text: &str) -> String {
    let line: String = text
        .chars()
        .filter(|ch| !matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}' | '\u{061c}'))
        .map(|ch| {
            if ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                ch
            }
        })
        .collect();
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The local issue to make of the issue `link` of GitHub, whose title
/// and body are `title` and `body`: with the link, and nothing else
/// than the title and the description, so that it waits in the Inbox.
/// The title is one line of no more than [`CAPTURED_TITLE_LIMIT`]
/// characters, the number of the issue when it has none, and the body
/// is cut to [`IMPORTED_BODY_LIMIT`] bytes.
pub fn imported_issue(link: &GithubLink, title: &str, body: &str) -> NewLocalIssue {
    let mut title: String = one_line(title).chars().take(CAPTURED_TITLE_LIMIT).collect();
    if title.is_empty() {
        title = link.to_string();
    }
    let body = body.trim();
    let description = (!body.is_empty()).then(|| {
        if body.len() <= IMPORTED_BODY_LIMIT {
            return body.to_owned();
        }
        let mark = '…';
        let mut end = IMPORTED_BODY_LIMIT - mark.len_utf8();
        while !body.is_char_boundary(end) {
            end -= 1;
        }
        let mut cut = body[..end].to_owned();
        cut.push(mark);
        cut
    });
    NewLocalIssue {
        title,
        description,
        github: Some(link.clone()),
        ..NewLocalIssue::default()
    }
}
