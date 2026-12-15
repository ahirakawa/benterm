//! The repositories whose issues Benterm may take up by itself: those of
//! `[auto_issues]` in the settings file whose folder and roles are there.
//!
//! Only the settings file of the user decides this. What a repository
//! holds is never read for it, so a change in a repository cannot widen
//! what Benterm does without being asked.

use std::path::{Path, PathBuf};

use benterm_config::{AutoIssueSettings, AutoRepository, Role};
use benterm_task::Git;
use gpui::{AppContext, Context};

use crate::BentermWindow;

/// The outcome of a check of the listed repositories.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutoRepositories {
    /// Those that can be used, in the order of the file, each with the
    /// real path of its main checkout.
    pub repositories: Vec<AutoRepository>,
    /// The folder of each of them as the file writes it.
    pub listed: Vec<PathBuf>,
    /// Why each of the others is left out, for the user.
    pub left_out: Vec<String>,
}

/// Checks the folders and roles of the repositories in `settings`. It
/// runs git, so it is not for the main thread.
pub fn check(
    settings: &AutoIssueSettings,
    roles: &[Role],
    home: Option<&Path>,
    git: &Git,
) -> AutoRepositories {
    let mut checked = AutoRepositories::default();
    for repository in &settings.repositories {
        let found = main_checkout(repository, home, git).and_then(|path| {
            if checked.repositories.iter().any(|other| other.path == path) {
                return Err("it is listed more than once".to_owned());
            }
            for name in [&repository.role, &repository.heavy_role] {
                if !roles.iter().any(|role| role.name == *name) {
                    return Err(format!("there is no role {name:?}"));
                }
            }
            Ok(path)
        });
        match found {
            Ok(path) => {
                checked.listed.push(repository.path.clone());
                checked.repositories.push(AutoRepository {
                    path,
                    ..repository.clone()
                });
            }
            Err(reason) => checked.left_out.push(format!(
                "auto_issues.repositories: {} is left out: {reason}",
                repository.path.display()
            )),
        }
    }
    checked
}

/// The real path of the folder of `repository`, which must be the top of
/// a main checkout itself. Going from another folder to the checkout git
/// names for it would let a `.git` file written there choose which
/// repository is used.
fn main_checkout(
    repository: &AutoRepository,
    home: Option<&Path>,
    git: &Git,
) -> Result<PathBuf, String> {
    let folder = repository
        .folder(home)
        .ok_or("the home directory is not known")?;
    let folder = folder
        .canonicalize()
        .map_err(|error| format!("the folder cannot be opened: {error}"))?;
    if !folder.is_dir() {
        return Err("it is not a folder".into());
    }
    let main = git
        .main_checkout(&folder)
        .map_err(|error| error.to_string())?;
    if main.canonicalize().ok().as_ref() != Some(&folder) {
        return Err(format!(
            "it is not the main checkout of its repository, which is {}",
            main.display()
        ));
    }
    Ok(folder)
}

impl BentermWindow {
    /// The repositories whose issues Benterm may take up by itself, as
    /// last checked.
    pub fn auto_repositories(&self) -> &[AutoRepository] {
        &self.settings.auto_repositories().repositories
    }

    /// Checks the listed repositories on a background thread, after the
    /// settings or the roles have changed. Until it is done none is used,
    /// so one taken off the list is out at once.
    pub(crate) fn check_auto_repositories(&mut self, cx: &mut Context<Self>) {
        self.keep_listed_pickups(cx);
        let settings = self.settings.auto_issues().clone();
        if settings.repositories.is_empty() {
            self.auto_check = None;
            self.settings.set_auto_repositories(Default::default());
            return;
        }
        self.settings.clear_auto_repositories();
        let roles = self.settings.roles().to_vec();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let git = self.git(self.shells.as_ref());
        let checked =
            cx.background_spawn(async move { check(&settings, &roles, home.as_deref(), &git) });
        // Takes the place of a check that still runs, which is dropped.
        self.auto_check = Some(cx.spawn(async move |this, cx| {
            let checked = checked.await;
            let _ = this.update(cx, |this, cx| {
                if checked.left_out != this.settings.auto_repositories().left_out {
                    this.dismissed = false;
                }
                this.follow_pickups(&checked, cx);
                this.settings.set_auto_repositories(checked);
                cx.notify();
            });
        }));
    }
}
