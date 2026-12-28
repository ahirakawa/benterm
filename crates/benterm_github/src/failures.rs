//! What is read of a pull request to hand to the agent of its task: the
//! failed checks with the logs of those GitHub Actions ran, and the
//! review comments of the user who is logged in to `gh`. Every call
//! only reads.

use serde::Deserialize;

use crate::graphql::{Outcome, RawCheck, run_gh, shown_name};
use crate::process::said;
use crate::{FailedCheck, GithubError, OwnReviewComment, PullRequestFailures, Repository};

pub(crate) fn pull_request_failures(
    github: &crate::Github,
    repository: &Repository,
    number: u64,
) -> Result<PullRequestFailures, GithubError> {
    let login = login(github)?;
    let checks = failed_checks(github, repository, number)?;
    let own_comments = own_comments(github, repository, number, &login)?;
    Ok(PullRequestFailures {
        checks,
        own_comments,
    })
}

/// The standard output of `gh` with `arguments`, if it ended well.
fn read(github: &crate::Github, arguments: &[&str]) -> Result<Vec<u8>, GithubError> {
    let output = run_gh(github, arguments)?;
    if !output.status.success() {
        return Err(GithubError::CommandFailed(said("gh", &output)));
    }
    Ok(output.stdout)
}

fn invalid(error: serde_json::Error) -> GithubError {
    GithubError::InvalidResponse(error.to_string())
}

/// The login of the user `gh` is logged in as.
fn login(github: &crate::Github) -> Result<String, GithubError> {
    let out = read(github, &["api", "user", "--jq", ".login"])?;
    let login = String::from_utf8_lossy(&out).trim().to_owned();
    if login.is_empty() {
        return Err(GithubError::InvalidResponse(
            "gh did not say who is logged in".into(),
        ));
    }
    Ok(login)
}

fn failed_checks(
    github: &crate::Github,
    repository: &Repository,
    number: u64,
) -> Result<Vec<FailedCheck>, GithubError> {
    #[derive(Deserialize)]
    struct Rollup {
        #[serde(rename = "statusCheckRollup", default)]
        rollup: Vec<RawCheck>,
    }
    let repo = repository.to_string();
    let out = read(
        github,
        &[
            "pr",
            "view",
            &number.to_string(),
            "--repo",
            &repo,
            "--json",
            "statusCheckRollup",
        ],
    )?;
    let rollup: Rollup = serde_json::from_slice(&out).map_err(invalid)?;
    let mut checks = Vec::new();
    for check in rollup.rollup {
        if check.outcome() != Outcome::Failed {
            continue;
        }
        let url = check.url().map(shown_name);
        let log = url
            .as_deref()
            .and_then(|url| actions_job(url, repository))
            .and_then(|job| {
                let job = job.to_string();
                let arguments = [
                    "run",
                    "view",
                    "--job",
                    &job,
                    "--repo",
                    &repo,
                    "--log-failed",
                ];
                // A log that cannot be read leaves the others.
                read(github, &arguments).ok()
            })
            .map(|log| String::from_utf8_lossy(&log).into_owned());
        checks.push(FailedCheck {
            name: shown_name(check.name()),
            url,
            log,
        });
    }
    Ok(checks)
}

/// The job of GitHub Actions in `repository` that `url` shows, as
/// `https://github.com/owner/name/actions/runs/1/job/2`.
fn actions_job(url: &str, repository: &Repository) -> Option<u64> {
    let rest = url.strip_prefix("https://github.com/")?;
    let mut parts = rest.split(['/', '?', '#']);
    let owner = parts.next()?;
    let name = parts.next()?;
    if !owner.eq_ignore_ascii_case(&repository.owner)
        || !name.eq_ignore_ascii_case(&repository.name)
    {
        return None;
    }
    let (Some("actions"), Some("runs"), Some(run), Some("job"), Some(job)) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return None;
    };
    run.parse::<u64>().ok()?;
    job.parse().ok()
}

#[derive(Deserialize)]
struct RawUser {
    #[serde(default)]
    login: String,
}

#[derive(Deserialize)]
struct RawComment {
    #[serde(default)]
    user: Option<RawUser>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    line: Option<u64>,
    #[serde(default)]
    original_line: Option<u64>,
    #[serde(default)]
    body: Option<String>,
}

impl RawComment {
    fn by(&self, login: &str) -> bool {
        self.user
            .as_ref()
            .is_some_and(|user| user.login.eq_ignore_ascii_case(login))
    }
}

/// The comments on the lines of the pull request and the bodies of its
/// reviews that `login` wrote, oldest first in each. What anyone else
/// wrote is dropped as soon as it is read.
fn own_comments(
    github: &crate::Github,
    repository: &Repository,
    number: u64,
    login: &str,
) -> Result<Vec<OwnReviewComment>, GithubError> {
    let mut own = Vec::new();
    for what in ["comments", "reviews"] {
        let path = format!("repos/{repository}/pulls/{number}/{what}?per_page=100");
        let out = read(github, &["api", &path])?;
        let comments: Vec<RawComment> = serde_json::from_slice(&out).map_err(invalid)?;
        own.extend(
            comments
                .into_iter()
                .filter(|comment| comment.by(login))
                .filter_map(|comment| {
                    let body = comment.body.filter(|body| !body.trim().is_empty())?;
                    Some(OwnReviewComment {
                        line: comment
                            .path
                            .as_ref()
                            .and(comment.line.or(comment.original_line)),
                        path: comment.path,
                        body,
                    })
                }),
        );
    }
    Ok(own)
}
