//! The repositories the form of a bot offers to choose from.

use std::path::PathBuf;

/// A repository the form of a bot offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotRepositoryChoice {
    /// The main checkout.
    pub root: PathBuf,
    /// The other bot that looks after it, which makes it one that cannot
    /// be chosen.
    pub taken_by: Option<String>,
}

/// The repositories `found`, then those of `own`, the repositories of
/// the bot the form changes, that were not found, each once. `others`
/// are the names and the repositories of the other bots.
pub fn bot_repository_choices(
    found: &[PathBuf],
    own: &[PathBuf],
    others: &[(String, Vec<PathBuf>)],
) -> Vec<BotRepositoryChoice> {
    let mut choices: Vec<BotRepositoryChoice> = Vec::new();
    for root in found.iter().chain(own) {
        if choices.iter().any(|choice| choice.root == *root) {
            continue;
        }
        let taken_by = others
            .iter()
            .find(|(_, repositories)| repositories.contains(root))
            .map(|(name, _)| name.clone());
        choices.push(BotRepositoryChoice {
            root: root.clone(),
            taken_by,
        });
    }
    choices
}
