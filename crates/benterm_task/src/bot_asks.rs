//! The questions file: `bot_asks.json` beside the session file.
//!
//! It holds what bots asked the user with `benterm bot ask`, until the
//! bot has been given the answer. An ask has one to
//! [`BOT_QUESTIONS_LIMIT`] questions, each with at most
//! [`BOT_OPTIONS_LIMIT`] choices; the user answers each with a choice or
//! in their own words. An answer the bot could not be given at once, as
//! when it was not running, stays here until it next starts.
//!
//! The file is read and changed as the tasks file is; see [`crate::store`].

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::TaskError;
use crate::store::{VERSION, now_ms, read, update};

/// The most questions one ask has.
pub const BOT_QUESTIONS_LIMIT: usize = 5;
/// The most choices one question has.
pub const BOT_OPTIONS_LIMIT: usize = 8;
/// The most bytes the questions and choices of one ask have, as many as
/// a report to a pane.
pub const BOT_ASK_LIMIT: usize = 64 << 10;
/// The most asks one bot waits with, as many reports as wait for a pane.
pub const BOT_ASKS_LIMIT: usize = 64;

/// What a message calls the file.
const WHAT: &str = "questions file";

/// One question of an ask, as the bot wrote it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotQuestion {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
}

/// What a bot asked, as the file has it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotAsk {
    /// Never given to another ask of the same file.
    pub id: u64,
    /// The name of the bot that asked.
    pub bot: String,
    pub questions: Vec<BotQuestion>,
    /// Milliseconds since 1970.
    pub asked_at_ms: u64,
    /// The answer to each question, in their order. Not there until the
    /// user has answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<Vec<String>>,
    /// What a newer build wrote, kept as it is.
    #[serde(flatten)]
    other: Map<String, Value>,
}

/// Why an ask or an answer was not kept. Nothing was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BotAskError {
    NoQuestion,
    /// Over [`BOT_QUESTIONS_LIMIT`].
    TooManyQuestions,
    /// The question at this place has over [`BOT_OPTIONS_LIMIT`] choices.
    TooManyOptions(usize),
    /// The question at this place has no text.
    EmptyQuestion(usize),
    /// A choice of the question at this place has no text.
    EmptyOption(usize),
    /// Over [`BOT_ASK_LIMIT`] bytes.
    TooLong,
    /// The bot waits with [`BOT_ASKS_LIMIT`] asks already.
    TooManyAsks,
    NoAsk(u64),
    Answered(u64),
    /// Not one answer with text for each question.
    WrongAnswers,
    Failed(TaskError),
}

impl fmt::Display for BotAskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoQuestion => f.write_str("an ask needs a question"),
            Self::TooManyQuestions => {
                write!(f, "an ask has at most {BOT_QUESTIONS_LIMIT} questions")
            }
            Self::TooManyOptions(at) => write!(
                f,
                "question {} has over {BOT_OPTIONS_LIMIT} choices",
                at + 1
            ),
            Self::EmptyQuestion(at) => write!(f, "question {} has no text", at + 1),
            Self::EmptyOption(at) => write!(f, "a choice of question {} has no text", at + 1),
            Self::TooLong => write!(
                f,
                "the questions and choices of an ask are at most {BOT_ASK_LIMIT} bytes"
            ),
            Self::TooManyAsks => write!(f, "the bot waits with {BOT_ASKS_LIMIT} questions already"),
            Self::NoAsk(id) => write!(f, "there is no ask {id}"),
            Self::Answered(id) => write!(f, "the ask {id} has been answered"),
            Self::WrongAnswers => f.write_str("each question needs an answer"),
            Self::Failed(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for BotAskError {}

impl From<TaskError> for BotAskError {
    fn from(error: TaskError) -> Self {
        Self::Failed(error)
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct AsksFile {
    version: u64,
    #[serde(default)]
    next_id: u64,
    #[serde(default)]
    asks: Vec<BotAsk>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

impl Default for AsksFile {
    fn default() -> Self {
        Self {
            version: VERSION,
            next_id: 1,
            asks: Vec::new(),
            other: Map::new(),
        }
    }
}

/// `bot_asks.json` beside the session file at `session`.
pub fn bot_asks_path_beside(session: &Path) -> PathBuf {
    session.with_file_name("bot_asks.json")
}

/// The questions file, or asks that are kept only as long as the store.
#[derive(Debug, Default)]
pub struct BotAsks {
    path: Option<PathBuf>,
    /// The asks of a store without a file.
    memory: Mutex<AsksFile>,
}

impl BotAsks {
    /// The store of the questions file at `path`. Nothing is read or
    /// written until the store is asked. Without a path the asks are
    /// kept in the store alone.
    pub fn open(path: Option<&Path>) -> Self {
        Self {
            path: path.map(Path::to_owned),
            memory: Mutex::default(),
        }
    }

    /// All asks, answered ones too, oldest first.
    pub fn asks(&self) -> Result<Vec<BotAsk>, TaskError> {
        match &self.path {
            Some(path) => Ok(read::<AsksFile>(path, WHAT)?.asks),
            None => Ok(self.memory.lock().expect("no holder panics").asks.clone()),
        }
    }

    /// The asks of the bot `bot` that have an answer it has not been
    /// given, oldest first.
    pub fn answered(&self, bot: &str) -> Result<Vec<BotAsk>, TaskError> {
        Ok(self
            .asks()?
            .into_iter()
            .filter(|ask| ask.bot == bot && ask.answers.is_some())
            .collect())
    }

    fn update<T, E: From<TaskError>>(
        &self,
        change: impl FnOnce(&mut AsksFile) -> Result<T, E>,
    ) -> Result<T, E> {
        match &self.path {
            Some(path) => update(path, WHAT, change),
            None => change(&mut self.memory.lock().expect("no holder panics")),
        }
    }

    /// Keeps the questions the bot `bot` asks, and gives the ask's number.
    pub fn ask(&self, bot: &str, questions: Vec<BotQuestion>) -> Result<u64, BotAskError> {
        check(&questions)?;
        self.update(|file| {
            let waiting = file.asks.iter().filter(|ask| ask.bot == bot).count();
            if waiting >= BOT_ASKS_LIMIT {
                return Err(BotAskError::TooManyAsks);
            }
            let used = file.asks.iter().map(|ask| ask.id).max().unwrap_or(0);
            let id = used.saturating_add(1).max(file.next_id);
            file.next_id = id.saturating_add(1);
            file.asks.push(BotAsk {
                id,
                bot: bot.to_owned(),
                questions,
                asked_at_ms: now_ms(),
                answers: None,
                other: Map::new(),
            });
            Ok(id)
        })
    }

    /// Keeps the user's answers to the ask `id`, one for each question,
    /// and gives the ask with them.
    pub fn answer(&self, id: u64, answers: Vec<String>) -> Result<BotAsk, BotAskError> {
        self.update(|file| {
            let ask = file
                .asks
                .iter_mut()
                .find(|ask| ask.id == id)
                .ok_or(BotAskError::NoAsk(id))?;
            if ask.answers.is_some() {
                return Err(BotAskError::Answered(id));
            }
            if answers.len() != ask.questions.len()
                || answers.iter().any(|answer| answer.trim().is_empty())
            {
                return Err(BotAskError::WrongAnswers);
            }
            ask.answers = Some(answers);
            Ok(ask.clone())
        })
    }

    /// Forgets the asks `ids`, whose bot has been given their answers.
    pub fn given(&self, ids: &[u64]) -> Result<(), TaskError> {
        self.update(|file| {
            file.asks.retain(|ask| !ids.contains(&ask.id));
            Ok(())
        })
    }

    /// Gives the asks of the bot `from` to the bot it is renamed `to`.
    pub fn rename_bot(&self, from: &str, to: &str) -> Result<(), TaskError> {
        self.update(|file| {
            for ask in file.asks.iter_mut().filter(|ask| ask.bot == from) {
                to.clone_into(&mut ask.bot);
            }
            Ok(())
        })
    }

    /// Forgets the asks of the bot `bot`, which was deleted.
    pub fn remove_bot(&self, bot: &str) -> Result<(), TaskError> {
        self.update(|file| {
            file.asks.retain(|ask| ask.bot != bot);
            Ok(())
        })
    }
}

fn check(questions: &[BotQuestion]) -> Result<(), BotAskError> {
    if questions.is_empty() {
        return Err(BotAskError::NoQuestion);
    }
    if questions.len() > BOT_QUESTIONS_LIMIT {
        return Err(BotAskError::TooManyQuestions);
    }
    let mut bytes = 0usize;
    for (at, question) in questions.iter().enumerate() {
        if question.text.trim().is_empty() {
            return Err(BotAskError::EmptyQuestion(at));
        }
        if question.options.len() > BOT_OPTIONS_LIMIT {
            return Err(BotAskError::TooManyOptions(at));
        }
        if question
            .options
            .iter()
            .any(|option| option.trim().is_empty())
        {
            return Err(BotAskError::EmptyOption(at));
        }
        bytes += question.text.len() + question.options.iter().map(String::len).sum::<usize>();
    }
    if bytes > BOT_ASK_LIMIT {
        return Err(BotAskError::TooLong);
    }
    Ok(())
}

/// `text` on one line: each run of blanks and control characters is one
/// space.
fn one_line(text: &str) -> String {
    text.split(|ch: char| ch.is_whitespace() || ch.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The answers of `ask` on one line, each after its question, as the bot
/// is given them in its terminal.
pub fn bot_answers_line(ask: &BotAsk) -> String {
    let answers = ask.answers.as_deref().unwrap_or_default();
    let parts: Vec<String> = ask
        .questions
        .iter()
        .zip(answers)
        .map(|(question, answer)| {
            format!(
                "「{}」への答え: {}",
                one_line(&question.text),
                one_line(answer)
            )
        })
        .collect();
    format!(
        "benterm bot ask の質問に利用者が答えました。{}",
        parts.join(" / ")
    )
}

/// The part of a bot's first message with the answers of `asks`, which
/// it was not given while it ran. Empty without any.
pub fn bot_answers_section(asks: &[BotAsk]) -> String {
    if asks.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = asks
        .iter()
        .map(|ask| format!("- {}", bot_answers_line(ask)))
        .collect();
    format!(
        "## 質問への答え\n前に出した質問に、Bot が動いていない間に利用者が答えました。\n{}\n",
        lines.join("\n")
    )
}
