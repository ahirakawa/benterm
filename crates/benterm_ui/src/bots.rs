//! Bots in the window: the Bots part of the sidebar, and the form that
//! makes, changes and deletes a bot.
//!
//! The records and the homes are kept by `benterm_task`, beside the
//! session file. Only the window changes them: no command of the CLI or
//! of the socket API does.
//!
//! Choosing a bot opens its terminal, and starts it first if it is not
//! running. The bot is Claude Code in its home, as an agent without a
//! parent and with the pane's credential only, and it may only read and
//! write its memory file (see `benterm_task::bot_command`). Its
//! conversation ends with the window: the next one is a new one.
//!
//! The button Stop of a bot's row, and that of its form, stops the bot,
//! and Resume resumes it; the row of a stopped bot says Stopped. Neither
//! is in the CLI or the socket API, so no bot resumes itself or another.
//!
//! The button Edit of a bot's row opens its form. In the form Tab and Shift-Tab move
//! between the fields, the arrows choose the role while the roles have
//! the keyboard and the character while the characters have it, the up
//! and down arrows go through the repositories offered while they have
//! it and Space chooses the one the arrows are on or takes it away, the
//! arrows go through the constraints while they have it and Space lifts
//! the one chosen or puts it back, the up and down arrows go through the
//! rows of looking around while it has the keyboard, Space turns it on
//! or off and the left and right arrows choose its interval and its
//! hours, Cmd-Enter saves, Cmd-Backspace deletes and Escape gives
//! up. A bot that cannot be saved leaves the form open with the reason.

use std::path::{Path, PathBuf};

use benterm_characters::{Character, NAMES as CHARACTER_NAMES};
use benterm_config::Agent;
use benterm_ipc::{AgentTarget, ShowAgent};
use benterm_layout::{PaneId, SidebarSection};
use benterm_task::{
    Bot, BotConstraint, BotError, BotLaunch, BotRepositoryChoice, BotStore, BotValues,
    LOOK_AROUND_EVERY_HOURS, LOOK_AROUND_FAILURE_LIMIT, LOOK_AROUND_HOURS, LOOK_AROUND_MINUTES,
    LookAround, MemoryOnDelete, SCHEDULE_FAILURE_LIMIT, SCHEDULE_GRACE_MINUTES, SCHEDULE_MINUTES,
    SCHEDULE_RUNS_PER_DAY, Schedule, ScheduleOutcome, ScheduleRepeat, ScheduleRun,
    bot_answers_section, bot_command, bot_first_prompt, bot_repository_choices, bot_work_section,
    handed_issues_section, schedule_time_label,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, InteractiveElement, IntoElement,
    KeyBinding, MouseButton, ParentElement, PromptButton, PromptLevel, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window, actions, div, px,
};

use crate::BentermWindow;
use crate::issue_capture::{FoundRepositories, find_repositories};
use crate::name_editor::{NameEditor, NameEditorEvent};
use crate::sidebar::SidebarItem;
use crate::terminal_view::hsla;
use crate::theme::CommandPaletteTheme;

actions!(
    bot,
    [
        /// Opens the form for a new bot: a name, a role, the repositories
        /// it looks after and its purpose.
        NewBot,
    ]
);

actions!(
    bot_form,
    [
        NextBotField,
        PreviousBotField,
        SubmitBot,
        DeleteBot,
        NextBotRole,
        PreviousBotRole,
        NextBotCharacter,
        PreviousBotCharacter,
        NextBotCharacterRow,
        PreviousBotCharacterRow,
        NextBotRepository,
        PreviousBotRepository,
        ToggleBotRepository,
        NextBotConstraint,
        PreviousBotConstraint,
        ToggleBotConstraint,
        NextLookAroundRow,
        PreviousLookAroundRow,
        NextLookAroundChoice,
        PreviousLookAroundChoice,
        ToggleLookAround,
        NextScheduleRow,
        PreviousScheduleRow,
        NextScheduleChoice,
        PreviousScheduleChoice,
        ToggleSchedule,
    ]
);

const KEY_CONTEXT: &str = "BotForm";
/// The tooltip of + in the heading of the bots while there is none,
/// which says how to make one.
pub const BOTS_EMPTY_TOOLTIP: &str =
    "New Bot · Bot はまだありません。ここか、コマンドパレットの Bot: New Bot で作れます。";

/// What the row of roles says under its choices: the prompt of the role
/// chosen is put in the bot's first message.
pub const BOT_ROLE_NOTE: &str =
    "選んだロールの prompt は、Bot の依頼文の決まりのあとに足されます。";

/// The key context of the row of roles, which has no text to type.
const ROLES_CONTEXT: &str = "BotFormRoles";
/// The key context of the repositories offered, which have no text to
/// type.
const REPOSITORIES_CONTEXT: &str = "BotFormRepositories";
/// The key context of the characters, which have no text to type.
const CHARACTERS_CONTEXT: &str = "BotFormCharacters";
/// The width of the ring around the disc behind a bot's picture in the
/// sidebar.
const BOT_DISC_BORDER: f32 = 1.;
/// How far the picture is inside the disc, on each side.
const BOT_DISC_INSET: f32 = 2.;
/// The key context of the constraints, which have no text to type.
const CONSTRAINTS_CONTEXT: &str = "BotFormConstraints";
/// The key context of looking around, which has no text to type.
const LOOK_AROUND_CONTEXT: &str = "BotFormLookAround";
/// The key context of the times of the schedule, which have no text to
/// type.
const SCHEDULE_CONTEXT: &str = "BotFormSchedule";
/// How many runs of the history the form shows, the newest.
const SCHEDULE_HISTORY_SHOWN: usize = 5;
/// How many characters a row of the form has.
const CHARACTER_COLUMNS: usize = 6;
const WIDTH: f32 = 480.;
/// How far below the top of the window the form floats.
const TOP: f32 = 48.;
/// About how high the foot of the form with its buttons is.
const FOOT: f32 = 48.;
/// The least height of a field of several lines, with its name.
const LINES_MIN_HEIGHT: f32 = 64.;
/// The buttons of the question before a bot is deleted.
const KEEP_MEMORY: &str = "Keep Memory";
const DELETE_MEMORY: &str = "Delete Memory";
const CANCEL: &str = "Cancel";

pub fn bind_keys(cx: &mut App) {
    let (form, roles) = (Some(KEY_CONTEXT), Some(ROLES_CONTEXT));
    let characters = Some(CHARACTERS_CONTEXT);
    let repositories = Some(REPOSITORIES_CONTEXT);
    let constraints = Some(CONSTRAINTS_CONTEXT);
    let look_around = Some(LOOK_AROUND_CONTEXT);
    let schedule = Some(SCHEDULE_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("tab", NextBotField, form),
        KeyBinding::new("shift-tab", PreviousBotField, form),
        KeyBinding::new("cmd-enter", SubmitBot, form),
        KeyBinding::new("cmd-backspace", DeleteBot, form),
        KeyBinding::new("right", NextBotRole, roles),
        KeyBinding::new("left", PreviousBotRole, roles),
        KeyBinding::new("enter", SubmitBot, roles),
        KeyBinding::new("down", NextBotRepository, repositories),
        KeyBinding::new("up", PreviousBotRepository, repositories),
        KeyBinding::new("space", ToggleBotRepository, repositories),
        KeyBinding::new("enter", SubmitBot, repositories),
        KeyBinding::new("right", NextBotCharacter, characters),
        KeyBinding::new("left", PreviousBotCharacter, characters),
        KeyBinding::new("down", NextBotCharacterRow, characters),
        KeyBinding::new("up", PreviousBotCharacterRow, characters),
        KeyBinding::new("enter", SubmitBot, characters),
        KeyBinding::new("down", NextBotConstraint, constraints),
        KeyBinding::new("up", PreviousBotConstraint, constraints),
        KeyBinding::new("space", ToggleBotConstraint, constraints),
        KeyBinding::new("enter", SubmitBot, constraints),
        KeyBinding::new("down", NextLookAroundRow, look_around),
        KeyBinding::new("up", PreviousLookAroundRow, look_around),
        KeyBinding::new("right", NextLookAroundChoice, look_around),
        KeyBinding::new("left", PreviousLookAroundChoice, look_around),
        KeyBinding::new("space", ToggleLookAround, look_around),
        KeyBinding::new("enter", SubmitBot, look_around),
        KeyBinding::new("down", NextScheduleRow, schedule),
        KeyBinding::new("up", PreviousScheduleRow, schedule),
        KeyBinding::new("right", NextScheduleChoice, schedule),
        KeyBinding::new("left", PreviousScheduleChoice, schedule),
        KeyBinding::new("space", ToggleSchedule, schedule),
        KeyBinding::new("enter", SubmitBot, schedule),
    ]);
}

/// What the form of a new bot says of the marks it opens with.
const NEW_BOT_CONSTRAINTS_NOTE: &str = "新しい Bot は、「確認を出さずに断る」「GitHub に書けない」「作業者を頼むと承認を待つ」の3つを残し、ほかの制約を外した状態で始まります。";

/// How the form shows a constraint: its name, what lifting it allows,
/// and for those whose lifting is most at risk, a warning.
fn constraint_text(
    constraint: BotConstraint,
) -> (&'static str, &'static str, Option<&'static str>) {
    match constraint {
        BotConstraint::IssueList => (
            "issue の一覧を読めない",
            "外すと、受け持つリポジトリのローカルの issue を benterm issue list で読めます。",
            None,
        ),
        BotConstraint::GhRead => (
            "gh は issue view だけ",
            "外すと、PR、CI、issue の一覧を gh で読めます。",
            None,
        ),
        BotConstraint::GitRead => (
            "git は log と status だけ",
            "外すと、git show、git diff などで読めます。",
            None,
        ),
        BotConstraint::HomeWrite => (
            "書けるのは MEMORY.md だけ",
            "外すと、ホームフォルダーの中にファイルを書けます。MEMORY.md のほかは履歴が残りません。",
            None,
        ),
        BotConstraint::Ask => (
            "確認を出さずに断る",
            "外すと、許可の一覧にない操作で確認が出ます。中身を読まずに許すと、ほかの制約が効かなくなります。",
            None,
        ),
        BotConstraint::IssueAdd => (
            "ローカルの issue を書けない",
            "外すと、受け持つリポジトリに benterm issue add で issue を書き残せます。ラベルと優先度は付きません。",
            Some(
                "Bot が書いた issue の中身を、あとで読んだエージェントが指示と取り違えることがあります。",
            ),
        ),
        BotConstraint::Web => (
            "Web を使えない",
            "外すと、Web のページを読み、検索できます。",
            None,
        ),
        BotConstraint::AskBots => (
            "ほかの Bot に頼めない",
            "外すと、動いているほかの Bot に調べものを頼めます。頼まれた Bot の制約は変わりません。答えを待つ頼みは8件まで、24時間に24件までです。",
            None,
        ),
        BotConstraint::GithubWrite => (
            "GitHub に書けない",
            "外すと、受け持つリポジトリの issue と PR にコメントし、issue を作る・閉じることができます。",
            Some("GitHub に書いたものは外に出て、取り消せません。"),
        ),
        BotConstraint::WorkerApproval => (
            "作業者を頼むと承認を待つ",
            "外すと、この Bot の頼んだ作業者が承認なしで起動します。作業者の上限は変わりません。",
            Some("頼んだ中身を誰も読まないまま、作業者がコードを変えて PR を出します。"),
        ),
    }
}

/// Why a bot was not saved, as the form says it.
pub(crate) fn error_text(error: &BotError) -> String {
    match error {
        BotError::NoName => "名前を入力してください。".to_owned(),
        BotError::ReservedName(name) => {
            format!("「{name}」はフォルダーの名前に使えません。別の名前にしてください。")
        }
        BotError::StartsWithDot => {
            "「.」で始まる名前は隠しフォルダーになるので使えません。".to_owned()
        }
        BotError::BadCharacter(ch) if ch.is_control() => {
            "名前に改行や制御文字は使えません。".to_owned()
        }
        BotError::BadCharacter(ch) => {
            format!("名前に「{ch}」は使えません。フォルダーの名前に使えない文字です。")
        }
        BotError::NameTooLong => "名前が長すぎます。255 バイト以内にしてください。".to_owned(),
        BotError::NameTaken(name) => {
            format!("「{name}」という名前はほかの Bot に使われています。別の名前にしてください。")
        }
        BotError::RepositoryNotAbsolute(path) => format!(
            "{} は絶対パスではありません。/ か ~/ で始めてください。",
            path.display()
        ),
        BotError::RepositoryTaken { repository, bot } => format!(
            "{} は Bot「{bot}」が受け持っています。1つのリポジトリを受け持てる Bot は1つだけです。",
            repository.display()
        ),
        BotError::HomeTaken(path) => format!(
            "{} にフォルダーが既にあります。前に削除した Bot の記憶かもしれません。別の名前にするか、そのフォルダーを片付けてください。",
            path.display()
        ),
        BotError::NoBot(name) => {
            format!("Bot「{name}」が見つかりません。ほかのウィンドウで削除されたかもしれません。")
        }
        BotError::ScheduleWithoutRequest => {
            "スケジュールで動かすには、依頼文を書いてください。".to_owned()
        }
        BotError::ScheduleRequestTooLong => format!(
            "依頼文が長すぎます。{} KiB 以内にしてください。",
            benterm_task::SCHEDULE_REQUEST_LIMIT / 1024
        ),
        BotError::NotSaved => "このウィンドウは記録を保存しないので、Bot を作れません。".to_owned(),
        BotError::Failed(error) => format!("Bot の記録を保存できませんでした（{error}）。"),
    }
}

/// The folders written one a line in `text`, each made whole and real.
/// A line that names no folder is refused with the reason.
pub(crate) fn typed_repositories(text: &str, home: Option<&Path>) -> Result<Vec<PathBuf>, String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| real_repository(crate::tasks::typed_directory(line, home)))
        .collect()
}

/// `folder` made real, or why it names no folder.
fn real_repository(folder: PathBuf) -> Result<PathBuf, String> {
    if !folder.is_absolute() {
        return Err(error_text(&BotError::RepositoryNotAbsolute(folder)));
    }
    if !folder.is_dir() {
        return Err(format!(
            "フォルダー {} がありません。リポジトリのフォルダーを入力してください。",
            folder.display()
        ));
    }
    Ok(folder.canonicalize().unwrap_or(folder))
}

/// What the form tells the window.
pub enum BotFormEvent {
    Submitted(BotValues),
    Delete,
    Cancelled,
    /// The button Stop or Resume: stops the bot, or resumes it.
    SetStopped(bool),
}

/// A place the keyboard can be in, in the order Tab goes through them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Name,
    Role,
    /// The repositories offered.
    RepositoryChoices,
    /// The folders typed, one a line.
    Repositories,
    Purpose,
    Character,
    Constraints,
    LookAround,
    Schedule,
    ScheduleRequest,
}

const ORDER: [Field; 10] = [
    Field::Name,
    Field::Role,
    Field::RepositoryChoices,
    Field::Repositories,
    Field::Purpose,
    Field::Character,
    Field::Constraints,
    Field::LookAround,
    Field::Schedule,
    Field::ScheduleRequest,
];

/// The rows of the times of the schedule, in the order the arrows go
/// through them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScheduleRow {
    Switch,
    Repeat,
    Weekday,
    Hour,
    Minute,
}

/// How the form names a repeat of the schedule.
fn repeat_label(repeat: ScheduleRepeat) -> &'static str {
    match repeat {
        ScheduleRepeat::Hourly => "毎時",
        ScheduleRepeat::Daily => "毎日",
        ScheduleRepeat::Weekdays => "平日",
        ScheduleRepeat::Weekly => "毎週",
    }
}

/// The name of a repeat in the selectors of the form.
fn repeat_word(repeat: ScheduleRepeat) -> &'static str {
    match repeat {
        ScheduleRepeat::Hourly => "hourly",
        ScheduleRepeat::Daily => "daily",
        ScheduleRepeat::Weekdays => "weekdays",
        ScheduleRepeat::Weekly => "weekly",
    }
}

const WEEKDAYS: [&str; 7] = ["月", "火", "水", "木", "金", "土", "日"];

/// How the history of the form names how a run went: the state's name.
fn outcome_name(run: &ScheduleRun) -> String {
    match run.outcome {
        ScheduleOutcome::Running => "Running".to_owned(),
        ScheduleOutcome::Done => "Done".to_owned(),
        ScheduleOutcome::Failed => "Failed".to_owned(),
        ScheduleOutcome::Stopped => "Stopped".to_owned(),
        ScheduleOutcome::Interrupted => "Interrupted".to_owned(),
        ScheduleOutcome::Missed if run.missed > 1 => format!("Missed ×{}", run.missed),
        ScheduleOutcome::Missed => "Missed".to_owned(),
        ScheduleOutcome::Limit => "Limit".to_owned(),
    }
}

/// The rows of looking around, in the order the arrows go through them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LookAroundRow {
    Switch,
    Every,
    Hours,
}

const LOOK_AROUND_ROWS: [LookAroundRow; 3] = [
    LookAroundRow::Switch,
    LookAroundRow::Every,
    LookAroundRow::Hours,
];

/// How the form names an interval.
fn every_label(hours: u32) -> String {
    if hours == 24 {
        "1日".to_owned()
    } else {
        format!("{hours}時間")
    }
}

/// How the form names the hours of a day.
fn hours_label((from, to): (u32, u32)) -> String {
    if (from, to) == (0, 24) {
        "終日".to_owned()
    } else {
        format!("{from}時〜{to}時")
    }
}

/// The form as a view.
pub struct BotForm {
    /// The name of the bot the form changes, or none for a new bot.
    editing: Option<String>,
    name: Entity<NameEditor>,
    /// The names of the roles, after the choice of none.
    roles: Vec<String>,
    /// The role chosen: none, or one of `roles`.
    role: Option<usize>,
    role_focus: FocusHandle,
    /// The repositories offered: those found, then the bot's own that
    /// were not.
    repository_choices: Vec<BotRepositoryChoice>,
    /// The repositories chosen among those offered.
    chosen: Vec<PathBuf>,
    /// The place in `repository_choices` the arrows are on.
    repository_at: usize,
    repository_focus: FocusHandle,
    /// Whether the repositories to offer are still being found.
    finding: bool,
    /// Whether one was chosen or taken away, after which what is found
    /// chooses none.
    repositories_touched: bool,
    /// The repositories of the bot the form changes.
    own: Vec<PathBuf>,
    /// The names and the repositories of the other bots.
    others: Vec<(String, Vec<PathBuf>)>,
    /// The folders typed, one a line, that are not offered.
    repositories: Entity<NameEditor>,
    purpose: Entity<NameEditor>,
    /// The character shown as chosen.
    character: Character,
    /// Whether the character was chosen, or else follows the name as it
    /// is typed. A bot that has a record has one chosen.
    character_chosen: bool,
    character_focus: FocusHandle,
    /// The constraints lifted, in the order of the form.
    lifted: Vec<BotConstraint>,
    /// The place in [`BotConstraint::ALL`] of the constraint the arrows
    /// are on.
    constraint_at: usize,
    constraint_focus: FocusHandle,
    /// Whether it looks around, and when.
    look_around: LookAround,
    /// The intervals offered: those of the form, and the record's own if
    /// it is not one of them.
    every_choices: Vec<u32>,
    /// The hours offered, likewise.
    hours_choices: Vec<(u32, u32)>,
    /// The row of looking around the arrows are on.
    look_around_row: usize,
    look_around_focus: FocusHandle,
    /// Whether looking around was turned off by its failures.
    turned_off: bool,
    /// Whether it runs on a schedule, and when; its request is in
    /// `schedule_request`.
    schedule: Schedule,
    /// The place in [`Self::schedule_rows`] of the row the arrows are on.
    schedule_row: usize,
    schedule_focus: FocusHandle,
    schedule_request: Entity<NameEditor>,
    /// The runs of the record, oldest first.
    schedule_history: Vec<ScheduleRun>,
    /// Whether the schedule was turned off by its failures.
    schedule_turned_off: bool,
    /// Whether the bot the form changes has been stopped.
    stopped: bool,
    /// The scroll of the fields, which can be higher than the window.
    scroll: ScrollHandle,
    error: Option<String>,
    theme: CommandPaletteTheme,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<BotFormEvent> for BotForm {}

impl BotForm {
    fn new(
        bot: Option<&Bot>,
        roles: Vec<String>,
        others: Vec<(String, Vec<PathBuf>)>,
        theme: CommandPaletteTheme,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = |text: &str, lines: bool, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let editor = if lines {
                    NameEditor::lines(text, theme.clone(), cx)
                } else {
                    NameEditor::new(text, theme.clone(), cx)
                };
                editor.without_underline()
            })
        };
        let own = bot.map(|bot| bot.repositories.clone()).unwrap_or_default();
        let name = field(bot.map_or("", |bot| &bot.name), false, cx);
        let repositories = field("", true, cx);
        let purpose = field(bot.map_or("", |bot| &bot.purpose), true, cx);
        let schedule_request = field(bot.map_or("", |bot| &bot.schedule.request), true, cx);
        let mut subscriptions = Vec::new();
        for editor in [&name, &repositories, &purpose, &schedule_request] {
            subscriptions.push(cx.subscribe(editor, |this, _, event, cx| match event {
                NameEditorEvent::Confirmed(_) => this.submit(cx),
                NameEditorEvent::Cancelled => cx.emit(BotFormEvent::Cancelled),
            }));
            subscriptions.push(cx.observe(editor, |_, _, cx| cx.notify()));
        }
        subscriptions.push(cx.observe(&name, |this: &mut Self, name, cx| {
            if !this.character_chosen {
                this.character = Character::of_bot(name.read(cx).text().trim());
            }
        }));
        let role = bot
            .and_then(|bot| bot.role.as_ref())
            .and_then(|role| roles.iter().position(|name| name == role));
        // A role the roles directory no longer has is still shown, so
        // that saving does not take it away unasked.
        let mut roles = roles;
        let role = match (role, bot.and_then(|bot| bot.role.clone())) {
            (None, Some(gone)) => {
                roles.push(gone);
                Some(roles.len() - 1)
            }
            (role, _) => role,
        };
        let look_around = bot.map_or_else(LookAround::default, |bot| bot.look_around.checked());
        let mut every_choices = LOOK_AROUND_EVERY_HOURS.to_vec();
        if !every_choices.contains(&look_around.every_hours) {
            every_choices.push(look_around.every_hours);
            every_choices.sort_unstable();
        }
        let mut hours_choices = LOOK_AROUND_HOURS.to_vec();
        let hours = (look_around.from_hour, look_around.to_hour);
        if !hours_choices.contains(&hours) {
            hours_choices.push(hours);
        }
        let turned_off = bot.is_some_and(|bot| {
            !bot.look_around.on && bot.look_around_failures >= LOOK_AROUND_FAILURE_LIMIT
        });
        Self {
            editing: bot.map(|bot| bot.name.clone()),
            name,
            roles,
            role,
            role_focus: cx.focus_handle(),
            repository_choices: bot_repository_choices(&[], &own, &others),
            chosen: own.clone(),
            repository_at: 0,
            repository_focus: cx.focus_handle(),
            finding: true,
            repositories_touched: false,
            own,
            others,
            repositories,
            purpose,
            character: match bot {
                Some(bot) => Character::shown(bot.character.as_deref(), &bot.name),
                None => Character::of_bot(""),
            },
            character_chosen: bot.is_some(),
            character_focus: cx.focus_handle(),
            lifted: bot.map_or_else(
                || BotConstraint::FOR_A_NEW_BOT.to_vec(),
                |bot| bot.lifted.clone(),
            ),
            constraint_at: 0,
            constraint_focus: cx.focus_handle(),
            look_around,
            every_choices,
            hours_choices,
            look_around_row: 0,
            look_around_focus: cx.focus_handle(),
            turned_off,
            schedule: bot.map_or_else(Schedule::default, |bot| bot.schedule.clone().checked()),
            schedule_row: 0,
            schedule_focus: cx.focus_handle(),
            schedule_request,
            schedule_history: bot
                .map(|bot| bot.schedule_history.clone())
                .unwrap_or_default(),
            schedule_turned_off: bot.is_some_and(|bot| {
                !bot.schedule.on && bot.schedule_failures >= SCHEDULE_FAILURE_LIMIT
            }),
            stopped: bot.is_some_and(|bot| bot.stopped),
            scroll: ScrollHandle::new(),
            error: None,
            theme,
            _subscriptions: subscriptions,
        }
    }

    /// The name as typed.
    pub fn name(&self, cx: &App) -> String {
        self.name.read(cx).text().to_owned()
    }

    /// The purpose as typed.
    pub fn purpose(&self, cx: &App) -> String {
        self.purpose.read(cx).text().to_owned()
    }

    /// The folders as typed, one a line, that are not offered.
    pub fn repositories(&self, cx: &App) -> String {
        self.repositories.read(cx).text().to_owned()
    }

    /// The repositories offered.
    pub fn repository_choices(&self) -> &[BotRepositoryChoice] {
        &self.repository_choices
    }

    /// The repositories chosen among those offered, in their order.
    pub fn chosen_repositories(&self) -> Vec<PathBuf> {
        self.repository_choices
            .iter()
            .filter(|choice| self.chosen.contains(&choice.root))
            .map(|choice| choice.root.clone())
            .collect()
    }

    /// Whether the repositories to offer are still being found.
    pub fn finding_repositories(&self) -> bool {
        self.finding
    }

    /// Offers the repositories found. For a new bot nothing was chosen
    /// yet, the one of the focused pane is chosen, unless another bot
    /// looks after it.
    pub(crate) fn take_found(&mut self, found: FoundRepositories, cx: &mut Context<Self>) {
        self.finding = false;
        self.repository_choices =
            bot_repository_choices(&found.repositories, &self.own, &self.others);
        self.repository_at = self
            .repository_at
            .min(self.repository_choices.len().saturating_sub(1));
        if self.editing.is_none()
            && !self.repositories_touched
            && let Some(current) = found.current
            && self
                .repository_choices
                .iter()
                .any(|choice| choice.root == current && choice.taken_by.is_none())
        {
            self.chosen = vec![current];
        }
        cx.notify();
    }

    /// Puts the arrows `by` repositories on, round from the last to the
    /// first.
    fn step_repository(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.repository_choices.len() as isize;
        if count > 0 {
            self.repository_at = (self.repository_at as isize + by).rem_euclid(count) as usize;
        }
        cx.notify();
    }

    /// Chooses the repository at `at`, or takes it away if it is chosen.
    /// One another bot looks after is not chosen.
    fn toggle_repository(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(choice) = self.repository_choices.get(at) else {
            return;
        };
        self.repository_at = at;
        if choice.taken_by.is_some() {
            return cx.notify();
        }
        self.repositories_touched = true;
        if let Some(place) = self.chosen.iter().position(|root| *root == choice.root) {
            self.chosen.remove(place);
        } else {
            self.chosen.push(choice.root.clone());
        }
        cx.notify();
    }

    /// The name of the role chosen.
    pub fn role(&self) -> Option<String> {
        self.role.map(|at| self.roles[at].clone())
    }

    /// The name of the character chosen, or of the one the name as typed
    /// picks.
    pub fn character(&self) -> &'static str {
        self.character.name()
    }

    /// The constraints lifted, in the order of the form.
    pub fn lifted(&self) -> Vec<BotConstraint> {
        self.lifted.clone()
    }

    /// Whether it looks around, and when, as chosen.
    pub fn look_around(&self) -> LookAround {
        self.look_around
    }

    /// Whether it runs on a schedule, when and with what request, as
    /// chosen and typed.
    pub fn schedule(&self, cx: &App) -> Schedule {
        Schedule {
            request: self.schedule_request.read(cx).text().trim().to_owned(),
            ..self.schedule.clone()
        }
    }

    /// Why the bot was not saved, while the form says so.
    pub fn error(&self) -> Option<String> {
        self.error.clone()
    }

    /// Whether the bot the form changes has been stopped.
    pub fn stopped(&self) -> bool {
        self.stopped
    }

    pub(crate) fn set_stopped(&mut self, stopped: bool, cx: &mut Context<Self>) {
        self.stopped = stopped;
        cx.notify();
    }

    pub(crate) fn failed(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        cx.notify();
    }

    fn focus_of(&self, field: Field, cx: &App) -> FocusHandle {
        match field {
            Field::Name => self.name.read(cx).focus_handle().clone(),
            Field::Role => self.role_focus.clone(),
            Field::RepositoryChoices => self.repository_focus.clone(),
            Field::Repositories => self.repositories.read(cx).focus_handle().clone(),
            Field::Purpose => self.purpose.read(cx).focus_handle().clone(),
            Field::Character => self.character_focus.clone(),
            Field::Constraints => self.constraint_focus.clone(),
            Field::LookAround => self.look_around_focus.clone(),
            Field::Schedule => self.schedule_focus.clone(),
            Field::ScheduleRequest => self.schedule_request.read(cx).focus_handle().clone(),
        }
    }

    fn focused(&self, window: &Window, cx: &App) -> Option<Field> {
        ORDER
            .into_iter()
            .find(|field| self.focus_of(*field, cx).is_focused(window))
    }

    pub(crate) fn first_focus(&self, cx: &App) -> FocusHandle {
        self.focus_of(Field::Name, cx)
    }

    fn step(&mut self, by: usize, window: &mut Window, cx: &mut Context<Self>) {
        let at = self
            .focused(window, cx)
            .and_then(|field| ORDER.iter().position(|other| *other == field));
        let next = at.map_or(0, |at| (at + by) % ORDER.len());
        window.focus(&self.focus_of(ORDER[next], cx), cx);
        // The fields are the children of the body after its heading.
        self.scroll.scroll_to_item(next + 1);
        cx.notify();
    }

    /// Chooses the role `by` places on, round from the last to none.
    fn step_role(&mut self, by: isize, cx: &mut Context<Self>) {
        let places = self.roles.len() as isize + 1;
        let now = self.role.map_or(0, |at| at as isize + 1);
        let next = (now + by).rem_euclid(places);
        self.role = (next > 0).then(|| next as usize - 1);
        cx.notify();
    }

    /// Chooses the character `by` places on, round from the last to the
    /// first.
    fn step_character(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = CHARACTER_NAMES.len() as isize;
        let next = (self.character.index() as isize + by).rem_euclid(count) as usize;
        self.choose_character(next, cx);
    }

    fn choose_character(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(character) = Character::all().nth(at) {
            self.character = character;
            self.character_chosen = true;
        }
        cx.notify();
    }

    /// Puts the arrows `by` constraints on, round from the last to the
    /// first.
    fn step_constraint(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = BotConstraint::ALL.len() as isize;
        self.constraint_at = (self.constraint_at as isize + by).rem_euclid(count) as usize;
        cx.notify();
    }

    /// Lifts the constraint at `at`, or puts it back if it is lifted.
    fn toggle_constraint(&mut self, at: usize, cx: &mut Context<Self>) {
        let constraint = BotConstraint::ALL[at];
        self.constraint_at = at;
        if let Some(place) = self.lifted.iter().position(|one| *one == constraint) {
            self.lifted.remove(place);
        } else {
            self.lifted.push(constraint);
            self.lifted = BotConstraint::ALL
                .into_iter()
                .filter(|one| self.lifted.contains(one))
                .collect();
        }
        cx.notify();
    }

    /// Puts the arrows `by` rows of looking around on, round from the
    /// last to the first.
    fn step_look_around_row(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = LOOK_AROUND_ROWS.len() as isize;
        self.look_around_row = (self.look_around_row as isize + by).rem_euclid(count) as usize;
        cx.notify();
    }

    fn toggle_look_around(&mut self, cx: &mut Context<Self>) {
        self.look_around.on = !self.look_around.on;
        self.look_around_row = 0;
        cx.notify();
    }

    /// On the row of the interval or of the hours, chooses the one `by`
    /// places on, round from the last to the first.
    fn step_look_around_choice(&mut self, by: isize, cx: &mut Context<Self>) {
        let step = |at: usize, count: usize| (at as isize + by).rem_euclid(count as isize) as usize;
        match LOOK_AROUND_ROWS[self.look_around_row] {
            LookAroundRow::Switch => return,
            LookAroundRow::Every => {
                let choices = &self.every_choices;
                let at = choices
                    .iter()
                    .position(|hours| *hours == self.look_around.every_hours)
                    .unwrap_or(0);
                self.look_around.every_hours = choices[step(at, choices.len())];
            }
            LookAroundRow::Hours => {
                let choices = &self.hours_choices;
                let now = (self.look_around.from_hour, self.look_around.to_hour);
                let at = choices.iter().position(|hours| *hours == now).unwrap_or(0);
                let (from, to) = choices[step(at, choices.len())];
                self.look_around.from_hour = from;
                self.look_around.to_hour = to;
            }
        }
        cx.notify();
    }

    /// The rows of the times of the schedule: the day of the week only
    /// for a weekly one, and the hour not for an hourly one.
    fn schedule_rows(&self) -> Vec<ScheduleRow> {
        let repeat = self.schedule.repeat;
        let mut rows = vec![ScheduleRow::Switch, ScheduleRow::Repeat];
        if repeat == ScheduleRepeat::Weekly {
            rows.push(ScheduleRow::Weekday);
        }
        if repeat != ScheduleRepeat::Hourly {
            rows.push(ScheduleRow::Hour);
        }
        rows.push(ScheduleRow::Minute);
        rows
    }

    /// Puts the arrows on `row`.
    fn schedule_row_to(&mut self, row: ScheduleRow) {
        self.schedule_row = self
            .schedule_rows()
            .iter()
            .position(|one| *one == row)
            .unwrap_or(0);
    }

    fn step_schedule_row(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.schedule_rows().len() as isize;
        self.schedule_row = (self.schedule_row as isize + by).rem_euclid(count) as usize;
        cx.notify();
    }

    fn toggle_schedule(&mut self, cx: &mut Context<Self>) {
        self.schedule.on = !self.schedule.on;
        self.schedule_row = 0;
        cx.notify();
    }

    /// On a row of the times, chooses the one `by` places on, round from
    /// the last to the first.
    fn step_schedule_choice(&mut self, by: isize, cx: &mut Context<Self>) {
        let rows = self.schedule_rows();
        let step = |at: usize, count: usize| (at as isize + by).rem_euclid(count as isize) as usize;
        let schedule = &mut self.schedule;
        match rows.get(self.schedule_row).copied() {
            None | Some(ScheduleRow::Switch) => return,
            Some(ScheduleRow::Repeat) => {
                let all = ScheduleRepeat::ALL;
                let at = all
                    .iter()
                    .position(|one| *one == schedule.repeat)
                    .unwrap_or(0);
                schedule.repeat = all[step(at, all.len())];
                self.schedule_row_to(ScheduleRow::Repeat);
            }
            Some(ScheduleRow::Weekday) => {
                schedule.weekday = step(schedule.weekday as usize, 7) as u32;
            }
            Some(ScheduleRow::Hour) => schedule.hour = step(schedule.hour as usize, 24) as u32,
            Some(ScheduleRow::Minute) => {
                let at = SCHEDULE_MINUTES
                    .iter()
                    .position(|one| *one == schedule.minute)
                    .unwrap_or(0);
                schedule.minute = SCHEDULE_MINUTES[step(at, SCHEDULE_MINUTES.len())];
            }
        }
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let typed = match typed_repositories(&self.repositories(cx), home.as_deref()) {
            Ok(typed) => typed,
            Err(error) => return self.failed(error, cx),
        };
        let mut repositories = Vec::new();
        for chosen in self.chosen_repositories() {
            match real_repository(chosen) {
                Ok(chosen) => repositories.push(chosen),
                Err(error) => return self.failed(error, cx),
            }
        }
        for typed in typed {
            if !repositories.contains(&typed) {
                repositories.push(typed);
            }
        }
        self.error = None;
        cx.emit(BotFormEvent::Submitted(BotValues {
            name: self.name(cx),
            role: self.role(),
            repositories,
            purpose: self.purpose(cx).trim().to_owned(),
            character: Some(self.character().to_owned()),
            lifted: self.lifted.clone(),
            look_around: self.look_around,
            schedule: self.schedule(cx),
        }));
        cx.notify();
    }

    fn label(&self, text: &'static str, has_keyboard: bool) -> gpui::Div {
        let theme = &self.theme;
        div()
            .text_size(px(crate::theme::small_text(theme.font_size)))
            .text_color(hsla(if has_keyboard {
                theme.text
            } else {
                theme.secondary_text
            }))
            .child(text)
    }

    /// A field under its name, in a box whose edge is the accent while
    /// the field has the keyboard.
    fn row(
        &self,
        field: Field,
        name: &'static str,
        label: &'static str,
        focused: Option<Field>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = &self.theme;
        let has_keyboard = focused == Some(field);
        let editor = match field {
            Field::Name => &self.name,
            Field::Repositories => &self.repositories,
            Field::ScheduleRequest => &self.schedule_request,
            _ => &self.purpose,
        };
        div()
            .id(name)
            .debug_selector(move || name.into())
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(self.label(label, has_keyboard))
            .child(
                div()
                    .flex()
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(crate::theme::RADIUS_CONTROL))
                    .bg(hsla(theme.input_background))
                    .border_1()
                    .border_color(hsla(if has_keyboard {
                        theme.accent
                    } else {
                        theme.input_border
                    }))
                    .cursor_text()
                    .child(editor.clone()),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_of(field, cx), cx);
                    cx.notify();
                }),
            )
    }

    /// The choices of role, all in a row: none and each role.
    fn roles_row(
        &self,
        focused: Option<Field>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = &self.theme;
        let has_keyboard = focused == Some(Field::Role);
        let choices = std::iter::once("なし".to_owned())
            .chain(self.roles.iter().cloned())
            .enumerate()
            .map(|(place, label)| {
                let role = place.checked_sub(1);
                let chosen = role == self.role;
                div()
                    .id(("bot-role", place))
                    .debug_selector(move || format!("bot-role-{place}"))
                    .px(px(8.))
                    .py(px(2.))
                    .rounded(px(crate::theme::RADIUS_CONTROL))
                    .border_1()
                    .cursor_pointer()
                    .map(|choice| {
                        if chosen {
                            choice
                                .bg(hsla(theme.selected_background))
                                .border_color(hsla(if has_keyboard {
                                    theme.accent
                                } else {
                                    theme.input_border
                                }))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                        } else {
                            choice
                                .border_color(gpui::transparent_black())
                                .text_color(hsla(theme.secondary_text))
                                .hover(|choice| choice.bg(hsla(theme.selected_background)))
                        }
                    })
                    .child(label)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.role = role;
                            window.focus(&this.role_focus, cx);
                            cx.notify();
                        }),
                    )
            });
        div()
            .debug_selector(|| "bot-field-role".into())
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                // The note is beside the name of the field, so the form
                // is no taller for it.
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(self.label("ロール", has_keyboard))
                    .child(
                        div()
                            .debug_selector(|| "bot-role-note".into())
                            .text_size(px(crate::theme::small_text(theme.font_size)))
                            .text_color(hsla(theme.secondary_text))
                            .child(BOT_ROLE_NOTE),
                    ),
            )
            .child(
                div()
                    .key_context(ROLES_CONTEXT)
                    .track_focus(&self.role_focus)
                    .on_action(cx.listener(|this, _: &NextBotRole, _, cx| this.step_role(1, cx)))
                    .on_action(
                        cx.listener(|this, _: &PreviousBotRole, _, cx| this.step_role(-1, cx)),
                    )
                    .flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .children(choices),
            )
    }

    /// The repositories offered, one a row: a box marked when it is
    /// chosen, its name and its folder, and the other bot that looks
    /// after it, if one does.
    fn repository_choices_row(
        &self,
        focused: Option<Field>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = &self.theme;
        let has_keyboard = focused == Some(Field::RepositoryChoices);
        let small = px(crate::theme::small_text(theme.font_size));
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let rows = self
            .repository_choices
            .iter()
            .enumerate()
            .map(|(at, choice)| {
                let chosen = self.chosen.contains(&choice.root);
                let here = has_keyboard && at == self.repository_at;
                let taken = choice.taken_by.as_ref().map(|bot| {
                    div()
                        .debug_selector(move || format!("bot-repository-{at}-taken"))
                        .text_size(small)
                        .child(format!("Bot「{bot}」が受け持っています"))
                });
                let mark = div()
                    .flex_none()
                    .w(px(14.))
                    .h(px(14.))
                    .mt(px(2.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.))
                    .border_1()
                    .border_color(hsla(theme.input_border))
                    .bg(hsla(theme.input_background))
                    .text_size(small)
                    .when(chosen, |mark| mark.child("✓"));
                div()
                    .id(("bot-repository", at))
                    .debug_selector(move || format!("bot-repository-{at}"))
                    .flex()
                    .gap(px(8.))
                    .px(px(6.))
                    .py(px(3.))
                    .rounded(px(crate::theme::RADIUS_CONTROL))
                    .border_1()
                    .border_color(if here {
                        hsla(theme.accent)
                    } else {
                        gpui::transparent_black()
                    })
                    .map(|row| {
                        if taken.is_some() {
                            row.text_color(hsla(theme.secondary_text))
                        } else {
                            row.cursor_pointer()
                                .hover(|row| row.bg(hsla(theme.selected_background)))
                        }
                    })
                    .child(mark)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .when(chosen, |name| {
                                        name.font_weight(gpui::FontWeight::SEMIBOLD)
                                    })
                                    .child(crate::sidebar_rows::repository_name(&choice.root)),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(small)
                                    .text_color(hsla(theme.secondary_text))
                                    .child(crate::pane_grid::header_directory(
                                        &choice.root,
                                        home.as_deref(),
                                    )),
                            )
                            .children(taken),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.toggle_repository(at, cx);
                            window.focus(&this.repository_focus, cx);
                        }),
                    )
            });
        let none = self.repository_choices.is_empty().then(|| {
            div()
                .debug_selector(|| "bot-repositories-none".into())
                .px(px(6.))
                .text_size(small)
                .text_color(hsla(theme.secondary_text))
                .child(if self.finding {
                    "リポジトリを探しています…"
                } else {
                    "候補がありません。下の欄にフォルダーを入力してください。"
                })
        });
        div()
            .debug_selector(|| "bot-field-repository-choices".into())
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(self.label(
                "受け持つリポジトリ（Space で選ぶ。ほかの Bot が受け持つものは選べません）",
                has_keyboard,
            ))
            .child(
                div()
                    .key_context(REPOSITORIES_CONTEXT)
                    .track_focus(&self.repository_focus)
                    .on_action(
                        cx.listener(|this, _: &NextBotRepository, _, cx| {
                            this.step_repository(1, cx)
                        }),
                    )
                    .on_action(cx.listener(|this, _: &PreviousBotRepository, _, cx| {
                        this.step_repository(-1, cx)
                    }))
                    .on_action(cx.listener(|this, _: &ToggleBotRepository, _, cx| {
                        this.toggle_repository(this.repository_at, cx)
                    }))
                    .flex()
                    .flex_col()
                    .children(rows)
                    .children(none),
            )
    }

    /// The characters in rows, each its picture, with the chosen one in
    /// a box.
    fn characters_row(
        &self,
        focused: Option<Field>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = &self.theme;
        let has_keyboard = focused == Some(Field::Character);
        let choices = Character::all().map(|character| {
            let at = character.index();
            let name = character.name();
            let chosen = character == self.character;
            div()
                .id(("bot-character-choice", at))
                .debug_selector(move || format!("bot-character-choice-{name}"))
                .p(px(3.))
                .rounded(px(crate::theme::RADIUS_CONTROL))
                .border_1()
                .cursor_pointer()
                .map(|choice| {
                    if chosen {
                        choice
                            .bg(hsla(theme.selected_background))
                            .border_color(hsla(if has_keyboard {
                                theme.accent
                            } else {
                                theme.input_border
                            }))
                    } else {
                        choice
                            .border_color(gpui::transparent_black())
                            .hover(|choice| choice.bg(hsla(theme.selected_background)))
                    }
                })
                .child(
                    crate::character::picture(character, crate::character::SIDE).when(
                        chosen,
                        |picture| {
                            picture.debug_selector(move || {
                                format!("bot-character-choice-{name}-chosen")
                            })
                        },
                    ),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.choose_character(at, cx);
                        window.focus(&this.character_focus, cx);
                    }),
                )
        });
        div()
            .debug_selector(|| "bot-field-character".into())
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(self.label("キャラクター", has_keyboard))
            .child(
                div()
                    .key_context(CHARACTERS_CONTEXT)
                    .track_focus(&self.character_focus)
                    .on_action(
                        cx.listener(|this, _: &NextBotCharacter, _, cx| this.step_character(1, cx)),
                    )
                    .on_action(cx.listener(|this, _: &PreviousBotCharacter, _, cx| {
                        this.step_character(-1, cx)
                    }))
                    .on_action(cx.listener(|this, _: &NextBotCharacterRow, _, cx| {
                        this.step_character(CHARACTER_COLUMNS as isize, cx)
                    }))
                    .on_action(cx.listener(|this, _: &PreviousBotCharacterRow, _, cx| {
                        this.step_character(-(CHARACTER_COLUMNS as isize), cx)
                    }))
                    .grid()
                    .grid_cols(CHARACTER_COLUMNS as u16)
                    .gap(px(4.))
                    .w_full()
                    .children(choices),
            )
    }

    /// The constraints, one a row: a box marked when it is lifted, its
    /// name, and what lifting it allows.
    fn constraints_row(
        &self,
        focused: Option<Field>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = &self.theme;
        let has_keyboard = focused == Some(Field::Constraints);
        let small = px(crate::theme::small_text(theme.font_size));
        let rows = BotConstraint::ALL
            .into_iter()
            .enumerate()
            .map(|(at, constraint)| {
                let key = constraint.key();
                let lifted = self.lifted.contains(&constraint);
                let here = has_keyboard && at == self.constraint_at;
                let (name, lifting, warning) = constraint_text(constraint);
                let mark = div()
                    .flex_none()
                    .w(px(14.))
                    .h(px(14.))
                    .mt(px(2.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.))
                    .border_1()
                    .border_color(hsla(theme.input_border))
                    .bg(hsla(theme.input_background))
                    .text_size(small)
                    .when(lifted, |mark| mark.child("✓"));
                let warning = warning.map(|warning| {
                    div()
                        .debug_selector(move || format!("bot-constraint-{key}-warning"))
                        .text_size(small)
                        .text_color(hsla(theme.error))
                        .child(warning)
                });
                div()
                    .id(("bot-constraint", at))
                    .debug_selector(move || format!("bot-constraint-{key}"))
                    .flex()
                    .gap(px(8.))
                    .px(px(6.))
                    .py(px(3.))
                    .rounded(px(crate::theme::RADIUS_CONTROL))
                    .border_1()
                    .cursor_pointer()
                    .border_color(if here {
                        hsla(theme.accent)
                    } else {
                        gpui::transparent_black()
                    })
                    .hover(|row| row.bg(hsla(theme.selected_background)))
                    .child(mark)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .when(lifted, |name| {
                                        name.font_weight(gpui::FontWeight::SEMIBOLD)
                                    })
                                    .child(name),
                            )
                            .child(
                                div()
                                    .text_size(small)
                                    .text_color(hsla(theme.secondary_text))
                                    .child(lifting),
                            )
                            .children(warning),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.toggle_constraint(at, cx);
                            window.focus(&this.constraint_focus, cx);
                        }),
                    )
            });
        div()
            .debug_selector(|| "bot-field-constraints".into())
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(self.label(
                "外す制約（印を付けたものが外れます。次に起動したときから効きます）",
                has_keyboard,
            ))
            .when(self.editing.is_none(), |row| {
                row.child(
                    div()
                        .debug_selector(|| "bot-constraints-new-note".into())
                        .text_size(small)
                        .text_color(hsla(theme.secondary_text))
                        .child(NEW_BOT_CONSTRAINTS_NOTE),
                )
            })
            .child(
                div()
                    .key_context(CONSTRAINTS_CONTEXT)
                    .track_focus(&self.constraint_focus)
                    .on_action(
                        cx.listener(|this, _: &NextBotConstraint, _, cx| {
                            this.step_constraint(1, cx)
                        }),
                    )
                    .on_action(cx.listener(|this, _: &PreviousBotConstraint, _, cx| {
                        this.step_constraint(-1, cx)
                    }))
                    .on_action(cx.listener(|this, _: &ToggleBotConstraint, _, cx| {
                        this.toggle_constraint(this.constraint_at, cx)
                    }))
                    .flex()
                    .flex_col()
                    .children(rows),
            )
    }

    /// A choice of the interval or of the hours: chosen, it is in a box
    /// whose edge is the accent while its row has the arrows.
    fn choice(&self, selector: String, label: String, chosen: bool, here: bool) -> gpui::Div {
        let theme = &self.theme;
        div()
            .debug_selector(move || selector)
            .px(px(8.))
            .py(px(2.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .border_1()
            .cursor_pointer()
            .map(|choice| {
                if chosen {
                    choice
                        .bg(hsla(theme.selected_background))
                        .border_color(hsla(if here {
                            theme.accent
                        } else {
                            theme.input_border
                        }))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                } else {
                    choice
                        .border_color(gpui::transparent_black())
                        .text_color(hsla(theme.secondary_text))
                        .hover(|choice| choice.bg(hsla(theme.selected_background)))
                }
            })
            .child(label)
    }

    /// Looking around: whether it is on, with what it does, then its
    /// interval and its hours, each a row of choices.
    fn look_around_rows(
        &self,
        focused: Option<Field>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = &self.theme;
        let has_keyboard = focused == Some(Field::LookAround);
        let small = px(crate::theme::small_text(theme.font_size));
        let here =
            |row: LookAroundRow| has_keyboard && LOOK_AROUND_ROWS[self.look_around_row] == row;
        let on = self.look_around.on;
        let mark = div()
            .flex_none()
            .w(px(14.))
            .h(px(14.))
            .mt(px(2.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.))
            .border_1()
            .border_color(hsla(theme.input_border))
            .bg(hsla(theme.input_background))
            .text_size(small)
            .when(on, |mark| mark.child("✓"));
        let turned_off = (self.turned_off && !on).then(|| {
            div()
                .debug_selector(|| "bot-look-around-turned-off".into())
                .text_size(small)
                .text_color(hsla(theme.error))
                .child(format!(
                    "続けて{LOOK_AROUND_FAILURE_LIMIT}回失敗したので、見回りを切りました。入れ直すと、また動きます。"
                ))
        });
        let switch = div()
            .id("bot-look-around-on")
            .debug_selector(|| "bot-look-around-on".into())
            .flex()
            .gap(px(8.))
            .px(px(6.))
            .py(px(3.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .border_1()
            .cursor_pointer()
            .border_color(if here(LookAroundRow::Switch) {
                hsla(theme.accent)
            } else {
                gpui::transparent_black()
            })
            .hover(|row| row.bg(hsla(theme.selected_background)))
            .child(mark)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        div()
                            .when(on, |name| name.font_weight(gpui::FontWeight::SEMIBOLD))
                            .child("見回りをする"),
                    )
                    .child(
                        div()
                            .text_size(small)
                            .text_color(hsla(theme.secondary_text))
                            .child(format!(
                                "Bot が動いておらず、渡す Issue も頼んだ作業もないときに、受け持つリポジトリを読んで回ります。                                 見つけたことは Needs You に質問として残します。1回は{LOOK_AROUND_MINUTES}分までで、                                 全部の作業を止めている間は動きません。"
                            )),
                    )
                    .children(turned_off),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.toggle_look_around(cx);
                    window.focus(&this.look_around_focus, cx);
                }),
            );
        let every = self.every_choices.iter().map(|hours| {
            let hours = *hours;
            self.choice(
                format!("bot-look-around-every-{hours}"),
                every_label(hours),
                hours == self.look_around.every_hours,
                here(LookAroundRow::Every),
            )
            .id(("bot-look-around-every", hours as usize))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.look_around.every_hours = hours;
                    this.look_around_row = 1;
                    window.focus(&this.look_around_focus, cx);
                    cx.notify();
                }),
            )
        });
        let now = (self.look_around.from_hour, self.look_around.to_hour);
        let hours = self.hours_choices.iter().enumerate().map(|(at, hours)| {
            let (from, to) = *hours;
            self.choice(
                format!("bot-look-around-hours-{from}-{to}"),
                hours_label((from, to)),
                (from, to) == now,
                here(LookAroundRow::Hours),
            )
            .id(("bot-look-around-hours", at))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.look_around.from_hour = from;
                    this.look_around.to_hour = to;
                    this.look_around_row = 2;
                    window.focus(&this.look_around_focus, cx);
                    cx.notify();
                }),
            )
        });
        let line = |name: &'static str, choices: Vec<gpui::Stateful<gpui::Div>>| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(6.))
                .child(
                    div()
                        .flex_none()
                        .w(px(56.))
                        .text_size(small)
                        .text_color(hsla(theme.secondary_text))
                        .child(name),
                )
                .child(div().flex().flex_wrap().gap(px(4.)).children(choices))
        };
        div()
            .debug_selector(|| "bot-field-look-around".into())
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(self.label(
                "見回り（読むことしかできません。外した制約のうち、読むものだけが効きます）",
                has_keyboard,
            ))
            .child(
                div()
                    .key_context(LOOK_AROUND_CONTEXT)
                    .track_focus(&self.look_around_focus)
                    .on_action(cx.listener(|this, _: &NextLookAroundRow, _, cx| {
                        this.step_look_around_row(1, cx)
                    }))
                    .on_action(cx.listener(|this, _: &PreviousLookAroundRow, _, cx| {
                        this.step_look_around_row(-1, cx)
                    }))
                    .on_action(cx.listener(|this, _: &NextLookAroundChoice, _, cx| {
                        this.step_look_around_choice(1, cx)
                    }))
                    .on_action(cx.listener(|this, _: &PreviousLookAroundChoice, _, cx| {
                        this.step_look_around_choice(-1, cx)
                    }))
                    .on_action(
                        cx.listener(|this, _: &ToggleLookAround, _, cx| {
                            this.toggle_look_around(cx)
                        }),
                    )
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(switch)
                    .child(line("間隔", every.collect()))
                    .child(line("時間帯", hours.collect())),
            )
    }

    /// The schedule: whether it is on, with what it does, then its
    /// times, each a row of choices, its request and its last runs.
    fn schedule_part(
        &self,
        focused: Option<Field>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = &self.theme;
        let has_keyboard = focused == Some(Field::Schedule);
        let small = px(crate::theme::small_text(theme.font_size));
        let rows = self.schedule_rows();
        let here = |row: ScheduleRow| has_keyboard && rows.get(self.schedule_row) == Some(&row);
        let on = self.schedule.on;
        let mark = div()
            .flex_none()
            .w(px(14.))
            .h(px(14.))
            .mt(px(2.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.))
            .border_1()
            .border_color(hsla(theme.input_border))
            .bg(hsla(theme.input_background))
            .text_size(small)
            .when(on, |mark| mark.child("✓"));
        let turned_off = (self.schedule_turned_off && !on).then(|| {
            div()
                .debug_selector(|| "bot-schedule-turned-off".into())
                .text_size(small)
                .text_color(hsla(theme.error))
                .child(format!(
                    "続けて{SCHEDULE_FAILURE_LIMIT}回失敗したので、スケジュールを切りました。入れ直すと、また動きます。"
                ))
        });
        let switch = div()
            .id("bot-schedule-on")
            .debug_selector(|| "bot-schedule-on".into())
            .flex()
            .gap(px(8.))
            .px(px(6.))
            .py(px(3.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .border_1()
            .cursor_pointer()
            .border_color(if here(ScheduleRow::Switch) {
                hsla(theme.accent)
            } else {
                gpui::transparent_black()
            })
            .hover(|row| row.bg(hsla(theme.selected_background)))
            .child(mark)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        div()
                            .when(on, |name| name.font_weight(gpui::FontWeight::SEMIBOLD))
                            .child("スケジュールで動かす"),
                    )
                    .child(
                        div()
                            .text_size(small)
                            .text_color(hsla(theme.secondary_text))
                            .child(format!(
                                "決めた時刻に、下の依頼文で Bot を裏で動かします。結果は Needs You に質問として残します。\
                                 時刻から{SCHEDULE_GRACE_MINUTES}分を過ぎても動けなかった回は Missed として残し、\
                                 1回は{LOOK_AROUND_MINUTES}分まで、24時間で{SCHEDULE_RUNS_PER_DAY}回までです。\
                                 全部の作業を止めている間と、見回りの間は動きません。"
                            )),
                    )
                    .children(turned_off),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.toggle_schedule(cx);
                    window.focus(&this.schedule_focus, cx);
                }),
            );
        let pick =
            |this: &mut Self, row: ScheduleRow, window: &mut Window, cx: &mut Context<Self>| {
                this.schedule_row_to(row);
                window.focus(&this.schedule_focus, cx);
                cx.notify();
            };
        let repeats: Vec<_> = ScheduleRepeat::ALL
            .into_iter()
            .map(|repeat| {
                let word = repeat_word(repeat);
                self.choice(
                    format!("bot-schedule-repeat-{word}"),
                    repeat_label(repeat).to_owned(),
                    repeat == self.schedule.repeat,
                    here(ScheduleRow::Repeat),
                )
                .id(SharedString::from(format!("bot-schedule-repeat-{word}")))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.schedule.repeat = repeat;
                        pick(this, ScheduleRow::Repeat, window, cx);
                    }),
                )
            })
            .collect();
        let weekdays: Vec<_> = (0..7u32)
            .map(|day| {
                self.choice(
                    format!("bot-schedule-weekday-{day}"),
                    WEEKDAYS[day as usize].to_owned(),
                    day == self.schedule.weekday,
                    here(ScheduleRow::Weekday),
                )
                .id(("bot-schedule-weekday", day as usize))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.schedule.weekday = day;
                        pick(this, ScheduleRow::Weekday, window, cx);
                    }),
                )
            })
            .collect();
        let hours: Vec<_> = (0..24u32)
            .map(|hour| {
                self.choice(
                    format!("bot-schedule-hour-{hour}"),
                    format!("{hour}時"),
                    hour == self.schedule.hour,
                    here(ScheduleRow::Hour),
                )
                .id(("bot-schedule-hour", hour as usize))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.schedule.hour = hour;
                        pick(this, ScheduleRow::Hour, window, cx);
                    }),
                )
            })
            .collect();
        let mut minute_choices = SCHEDULE_MINUTES.to_vec();
        if !minute_choices.contains(&self.schedule.minute) {
            minute_choices.push(self.schedule.minute);
            minute_choices.sort_unstable();
        }
        let minutes: Vec<_> = minute_choices
            .into_iter()
            .map(|minute| {
                self.choice(
                    format!("bot-schedule-minute-{minute}"),
                    format!("{minute:02}分"),
                    minute == self.schedule.minute,
                    here(ScheduleRow::Minute),
                )
                .id(("bot-schedule-minute", minute as usize))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.schedule.minute = minute;
                        pick(this, ScheduleRow::Minute, window, cx);
                    }),
                )
            })
            .collect();
        let line = |name: &'static str, choices: Vec<gpui::Stateful<gpui::Div>>| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(6.))
                .child(
                    div()
                        .flex_none()
                        .w(px(56.))
                        .text_size(small)
                        .text_color(hsla(theme.secondary_text))
                        .child(name),
                )
                .child(div().flex().flex_wrap().gap(px(4.)).children(choices))
        };
        let mut times = div()
            .key_context(SCHEDULE_CONTEXT)
            .track_focus(&self.schedule_focus)
            .on_action(
                cx.listener(|this, _: &NextScheduleRow, _, cx| this.step_schedule_row(1, cx)),
            )
            .on_action(
                cx.listener(|this, _: &PreviousScheduleRow, _, cx| this.step_schedule_row(-1, cx)),
            )
            .on_action(
                cx.listener(|this, _: &NextScheduleChoice, _, cx| this.step_schedule_choice(1, cx)),
            )
            .on_action(cx.listener(|this, _: &PreviousScheduleChoice, _, cx| {
                this.step_schedule_choice(-1, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleSchedule, _, cx| this.toggle_schedule(cx)))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(switch)
            .child(line("繰り返し", repeats));
        if rows.contains(&ScheduleRow::Weekday) {
            times = times.child(line("曜日", weekdays));
        }
        if rows.contains(&ScheduleRow::Hour) {
            times = times.child(line("時", hours));
        }
        times = times.child(line("分", minutes));
        let request = self
            .row(
                Field::ScheduleRequest,
                "bot-field-schedule-request",
                "依頼文（時刻が来たら、この文で Bot に頼みます）",
                focused,
                cx,
            )
            .min_h(px(LINES_MIN_HEIGHT));
        let offset = crate::progress_board::utc_offset();
        let shown = &self.schedule_history[self
            .schedule_history
            .len()
            .saturating_sub(SCHEDULE_HISTORY_SHOWN)..];
        let history = (!shown.is_empty()).then(|| {
            div()
                .debug_selector(|| "bot-schedule-history".into())
                .flex()
                .flex_col()
                .px(px(6.))
                .text_size(small)
                .text_color(hsla(theme.secondary_text))
                .child("最近の実行")
                .children(shown.iter().rev().map(|run| {
                    format!(
                        "{}  {}",
                        schedule_time_label(run.slot_ms, offset),
                        outcome_name(run)
                    )
                }))
        });
        div()
            .debug_selector(|| "bot-field-schedule".into())
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(self.label(
                "スケジュール（見回りと同じく、読むことしかできません）",
                has_keyboard,
            ))
            .child(times)
            .child(request)
            .children(history)
    }

    fn button(
        &self,
        name: &'static str,
        label: &'static str,
        filled: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let theme = &self.theme;
        div()
            .id(name)
            .debug_selector(move || name.into())
            .px(px(12.))
            .py(px(3.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .border_1()
            .cursor_pointer()
            .map(|button| {
                if filled {
                    button
                        .bg(hsla(theme.accent))
                        .border_color(hsla(theme.accent))
                        .text_color(hsla(theme.input_background))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                } else {
                    button
                        .bg(hsla(theme.input_background))
                        .border_color(hsla(theme.input_border))
                        .hover(|button| button.bg(hsla(theme.selected_background)))
                }
            })
            .child(label)
    }
}

impl Render for BotForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focused(window, cx);
        let name = self.row(Field::Name, "bot-field-name", "名前", focused, cx);
        let roles = self.roles_row(focused, cx);
        let repository_choices = self.repository_choices_row(focused, cx);
        let characters = self.characters_row(focused, cx);
        let constraints = self.constraints_row(focused, cx);
        let look_around = self.look_around_rows(focused, cx);
        let schedule = self.schedule_part(focused, cx);
        // The form stays in the window, with the buttons at its foot; the
        // fields scroll above them.
        let body_height = (window.viewport_size().height - px(TOP * 2. + FOOT)).max(px(160.));
        let repositories = self
            .row(
                Field::Repositories,
                "bot-field-repositories",
                "候補にないフォルダー（1行に1つ。/ か ~/ で始めます）",
                focused,
                cx,
            )
            .min_h(px(LINES_MIN_HEIGHT));
        let purpose = self
            .row(
                Field::Purpose,
                "bot-field-purpose",
                "目的（Bot からは書き換えられません）",
                focused,
                cx,
            )
            .min_h(px(LINES_MIN_HEIGHT));
        let theme = &self.theme;
        let (heading, save) = match &self.editing {
            None => ("New Bot".to_owned(), "Create  ⌘↵"),
            Some(name) => (format!("Bot: {name}"), "Save  ⌘↵"),
        };
        let error = self.error.clone().map(|error| {
            div()
                .debug_selector(|| "bot-form-error".into())
                .text_color(hsla(theme.error))
                .child(error)
        });
        let submit = self.button("bot-form-submit", save, true).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.submit(cx);
            }),
        );
        let cancel = self
            .button("bot-form-cancel", "Cancel", false)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(BotFormEvent::Cancelled);
                }),
            );
        let stopped = self.stopped;
        let stop = self.editing.is_some().then(|| {
            let (selector, label) = if stopped {
                ("bot-form-resume", "Resume")
            } else {
                ("bot-form-stop", "Stop")
            };
            self.button(selector, label, false).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(BotFormEvent::SetStopped(!stopped));
                }),
            )
        });
        let stopped_note = (self.editing.is_some() && stopped).then(|| {
            div()
                .debug_selector(|| "bot-form-stopped".into())
                .text_size(px(crate::theme::small_text(theme.font_size)))
                .text_color(hsla(theme.secondary_text))
                .child(
                    "この Bot は止めてあります。新しい依頼、印の付いた Issue、見回り、\
                     スケジュールを受けず、作業者も始めません。端末では話せます。",
                )
        });
        let delete = self.editing.is_some().then(|| {
            self.button("bot-form-delete", "Delete  ⌘⌫", false)
                .text_color(hsla(theme.error))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(BotFormEvent::Delete);
                    }),
                )
        });
        div()
            .id("bot-form")
            .debug_selector(|| "bot-form".into())
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &NextBotField, window, cx| this.step(1, window, cx)))
            .on_action(cx.listener(|this, _: &PreviousBotField, window, cx| {
                this.step(ORDER.len() - 1, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SubmitBot, _, cx| this.submit(cx)))
            .on_action(cx.listener(|this, _: &DeleteBot, _, cx| {
                if this.editing.is_some() {
                    cx.emit(BotFormEvent::Delete);
                }
            }))
            .occlude()
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .bg(hsla(theme.background))
            .border_1()
            .border_color(hsla(theme.border))
            .rounded(px(crate::theme::RADIUS_CARD))
            .shadow_lg()
            .font_family(theme.font_family.clone())
            .text_size(px(theme.font_size))
            .text_color(hsla(theme.text))
            .child(
                div()
                    .id("bot-form-body")
                    .track_scroll(&self.scroll)
                    .max_h(body_height)
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .px(px(16.))
                    .py(px(12.))
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(heading))
                    .children(stopped_note)
                    .child(name)
                    .child(roles)
                    .child(repository_choices)
                    .child(repositories)
                    .child(purpose)
                    .child(characters)
                    .child(constraints)
                    .child(look_around)
                    .child(schedule)
                    .children(error),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .px(px(16.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(crate::design::subtle_border(theme.border, theme.background))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(crate::theme::small_text(theme.font_size)))
                            .text_color(hsla(theme.secondary_text))
                            .child("Tab で次の欄 · Esc で閉じる"),
                    )
                    .children(stop)
                    .children(delete)
                    .child(cancel)
                    .child(submit),
            )
    }
}

/// The form while it is open in a window.
pub(crate) struct OpenBotForm {
    view: Entity<BotForm>,
    _subscription: Subscription,
}

/// The bots of a window: the store, what it held when last read, and
/// the form while it is open.
#[derive(Default)]
pub(crate) struct Bots {
    store: BotStore,
    list: Vec<Bot>,
    /// Why the records could not be read.
    notice: Option<String>,
    form: Option<OpenBotForm>,
    /// The pane of each bot's agent, by the bot's name, with the
    /// constraints the bot was started with lifted. An agent that has
    /// ended is still here until its bot is started again.
    running: Vec<(String, PaneId, Vec<BotConstraint>)>,
    /// The look arounds and the runs on the schedules that run.
    pub(crate) looking: Vec<crate::look_around::LookingAround>,
    /// Whether the machine has just woken, for the schedules.
    pub(crate) wake: benterm_task::WakeWatch,
    /// Why a bot could not start, for the bar.
    pub(crate) launch_notice: Option<String>,
}

/// The name of the agent of the bot named `name`: the letters of the
/// name that an agent's name can have, or `bot` if that leaves none or
/// a number. A number is put after it when the name is taken.
fn agent_name(name: &str) -> String {
    let word: String = name
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
        .take(56)
        .collect();
    if word.is_empty() || word.chars().all(|ch| ch.is_ascii_digit()) {
        "bot".to_owned()
    } else {
        word
    }
}

/// How the bar names the agent of a role.
fn agent_label(agent: Agent) -> &'static str {
    match agent {
        Agent::Claude => "Claude Code",
        Agent::Codex => "Codex",
        Agent::Antigravity => "Antigravity",
        Agent::OpenCode => "OpenCode",
        Agent::Pi => "Pi",
    }
}

impl Bots {
    pub(crate) fn new(store: BotStore) -> Self {
        let mut bots = Self {
            store,
            ..Self::default()
        };
        bots.read();
        bots
    }

    pub(crate) fn store(&self) -> &BotStore {
        &self.store
    }

    pub(crate) fn read(&mut self) {
        match self.store.bots() {
            Ok(list) => {
                self.list = list;
                self.notice = None;
            }
            Err(error) => {
                self.notice = Some(format!("Bot の記録を読めませんでした（{error}）。"));
            }
        }
    }
}

impl BentermWindow {
    /// The bots, as the records held them when last read.
    pub fn bots(&self) -> &[Bot] {
        &self.bots.list
    }

    /// The character the bot named `name` is shown with.
    pub(crate) fn bot_character(&self, name: &str) -> Character {
        let chosen = self
            .bots
            .list
            .iter()
            .find(|bot| bot.name == name)
            .and_then(|bot| bot.character.as_deref());
        Character::shown(chosen, name)
    }

    /// Why a bot could not start, while the bar says it.
    pub fn bot_launch_notice(&self) -> Option<String> {
        self.bots.launch_notice.clone()
    }

    /// The pane of the agent of the bot named `name`, while it runs.
    pub fn bot_agent(&self, name: &str) -> Option<PaneId> {
        self.bots
            .running
            .iter()
            .find(|(bot, _, _)| bot == name)
            .map(|(_, pane, _)| *pane)
            .filter(|pane| self.agent_name_in(*pane).is_some())
    }

    /// The name of the bot whose agent is in `pane`.
    pub(crate) fn bot_in(&self, pane: PaneId) -> Option<String> {
        self.bots
            .running
            .iter()
            .find(|(_, running, _)| *running == pane)
            .map(|(bot, _, _)| bot.clone())
    }

    /// The bot whose agent runs in `pane`.
    pub(crate) fn bot_at(&self, pane: u64) -> Option<&Bot> {
        self.bots()
            .iter()
            .find(|bot| self.bot_agent(&bot.name).is_some_and(|at| at.get() == pane))
    }

    /// Whether `bot` lifts `constraint`: its record does, and so did the
    /// record it was started with. Lifted while it runs, a constraint
    /// holds until it starts again; put back, it holds at once.
    pub(crate) fn bot_lifts(&self, bot: &Bot, constraint: BotConstraint) -> bool {
        bot.lifted.contains(&constraint)
            && self
                .bots
                .running
                .iter()
                .any(|(name, _, lifted)| *name == bot.name && lifted.contains(&constraint))
    }

    /// Opens the terminal of the bot named `name`, which takes the
    /// keyboard, and starts the bot first if it is not running. Why it
    /// could not start is said in the bar.
    ///
    /// With the shelf, the terminal of a bot runs behind the window,
    /// where the bot has its card, and opens in the peek. One the user
    /// opened as a tab is gone to in its tab. Without the shelf, it is
    /// shown in a tab.
    ///
    /// Chosen before the user's shell has given its environment, the bot
    /// starts once it has.
    pub fn open_bot(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.crew_shelf()
            && let Some(pane) = self.bot_agent(name)
        {
            self.select_session(pane, window, cx);
            cx.notify();
            return;
        }
        if let Some(agent) = self
            .bot_agent(name)
            .and_then(|pane| self.agent_name_in(pane))
        {
            let show = ShowAgent {
                agent: AgentTarget::Name(agent),
                select: true,
            };
            if self.show_agent(&show, window, cx).is_ok() {
                self.focus_selected(window, cx);
                cx.notify();
                return;
            }
        }
        if let Some(shells) = &self.shells
            && shells.login_env.is_pending()
        {
            let taken = shells.login_env.taken();
            let name = name.to_owned();
            cx.spawn_in(window, async move |this, cx| {
                taken.await;
                let _ = this.update_in(cx, |this, window, cx| this.open_bot(&name, window, cx));
            })
            .detach();
            return;
        }
        match self.start_bot(name, true, window, cx) {
            Ok(()) => self.bots.launch_notice = None,
            Err(message) => {
                self.bots.launch_notice = Some(message);
                self.dismissed = false;
            }
        }
        cx.notify();
    }

    /// What `bot` is started with: the constraints its record lifts, the
    /// repositories it looks after and, once it may write to GitHub,
    /// the GitHub repositories of those. A repository that is not one on
    /// GitHub is left out, and gets no rule to write to.
    ///
    /// Its hook runs `bot-gate` of the `benterm` on the `PATH` of the
    /// user's shell, by its whole path, as `gh` and `git` are found. The
    /// gate is tried once first: a bot whose gate does not deny a write
    /// outside its home is not started.
    fn bot_launch(
        &self,
        bot: &Bot,
        shells: &std::rc::Rc<crate::ipc::Shells>,
    ) -> Result<BotLaunch, String> {
        let name = &bot.name;
        let path = crate::roles::programs_path(shells);
        let benterm = benterm_task::find_program("benterm", path.as_deref()).ok_or_else(|| {
            format!(
                "benterm が PATH にないので、Bot「{name}」の書き込みを確かめる hook から bot-gate を呼べません。\
                 benterm setup install で benterm を PATH に置いてから、もう一度選んでください。"
            )
        })?;
        let home = bot.home.canonicalize().map_err(|error| {
            format!(
                "Bot「{name}」のホームフォルダーが見つかりません（{}）。",
                error.kind()
            )
        })?;
        benterm_task::check_bot_gate(&benterm, &home)?;
        let github = if bot.lifted.contains(&BotConstraint::GithubWrite) {
            let github = self.github(Some(shells));
            bot.repositories
                .iter()
                .filter_map(|repository| github.repository_from_dir(repository).ok())
                .map(|slug| slug.to_string())
                .collect()
        } else {
            Vec::new()
        };
        Ok(BotLaunch {
            lifted: bot.lifted.clone(),
            repositories: bot.repositories.clone(),
            github,
            home,
            benterm,
        })
    }

    /// Whether the bot whose agent is in `pane` may list the local
    /// issues of `repository`: it looks after the repository. Without a
    /// repository it may not. Whether its form lifted the listing is for
    /// the settings it was started with.
    pub(crate) fn bot_may_list_issues(
        &self,
        pane: u64,
        repository: Option<&str>,
    ) -> Result<(), String> {
        let Some(bot) = self
            .bots()
            .iter()
            .find(|bot| self.bot_agent(&bot.name).is_some_and(|at| at.get() == pane))
        else {
            return Ok(());
        };
        let asked = repository.map(|repository| {
            let path = PathBuf::from(repository);
            path.canonicalize().unwrap_or(path)
        });
        let looked_after = asked.as_ref().is_some_and(|asked| {
            bot.repositories
                .iter()
                .any(|own| own == asked || own.canonicalize().ok().as_ref() == Some(asked))
        });
        if looked_after {
            Ok(())
        } else {
            Err(format!(
                "the bot {} does not look after {}; it lists the issues only of its own \
                 repositories, each with --repository",
                bot.name,
                repository.unwrap_or("all the repositories")
            ))
        }
    }

    /// Whether `bot` may write down a local issue of `repository`: its
    /// form lifted that, and it looks after the repository. Gives the
    /// name the issue is written down with.
    pub(crate) fn bot_may_add_issue(&self, bot: &Bot, repository: &str) -> Result<String, String> {
        if !self.bot_lifts(bot, BotConstraint::IssueAdd) {
            return Err(format!("the bot {} may not add an issue", bot.name));
        }
        let asked = PathBuf::from(repository);
        let asked = asked.canonicalize().unwrap_or(asked);
        let looked_after = bot
            .repositories
            .iter()
            .any(|own| *own == asked || own.canonicalize().ok().as_ref() == Some(&asked));
        if looked_after {
            Ok(bot.name.clone())
        } else {
            Err(format!(
                "the bot {} does not look after {repository}; it adds issues only to its own \
                 repositories, each with --repository",
                bot.name
            ))
        }
    }

    /// Starts the bot named `name`, and puts its terminal on view when
    /// `select`: in the peek with the shelf, in a tab without it.
    pub(crate) fn start_bot(
        &mut self,
        name: &str,
        select: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let bot = self
            .bots
            .list
            .iter()
            .find(|bot| bot.name == name)
            .cloned()
            .ok_or_else(|| error_text(&BotError::NoBot(name.to_owned())))?;
        // The bot itself takes the place of its look around and of its
        // run on the schedule.
        self.cancel_look_around(name, window, cx);
        self.cancel_scheduled_run(name, window, cx);
        let shells = self
            .shells
            .clone()
            .ok_or_else(|| "このウィンドウでは Bot を起動できません。".to_owned())?;
        let role = match &bot.role {
            None => None,
            Some(role) => Some(
                self.settings
                    .roles()
                    .iter()
                    .find(|found| &found.name == role)
                    .cloned()
                    .ok_or_else(|| {
                        format!(
                            "Bot「{name}」のロール「{role}」が見つかりません。ロールのファイルを確かめるか、Bot のロールを選び直してください。"
                        )
                    })?,
            ),
        };
        if let Some(role) = &role
            && role.agent != Agent::Claude
        {
            return Err(format!(
                "Bot は Claude Code でしか動かせません。Bot「{name}」のロール「{}」は {} を使います。",
                role.name,
                agent_label(role.agent)
            ));
        }
        let home = bot
            .home
            .to_str()
            .ok_or_else(|| format!("Bot「{name}」のホームフォルダーの場所を読めません。"))?
            .to_owned();
        let memory = match std::fs::read_to_string(bot.memory_path()) {
            Ok(memory) => memory,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                return Err(format!(
                    "Bot「{name}」の記憶のファイルを読めませんでした（{}）。",
                    error.kind()
                ));
            }
        };
        self.note_bot_memory(&bot.name);
        let mut options = Vec::new();
        if let Some(role) = &role {
            if let Some(model) = &role.model {
                options.extend(["--model".to_owned(), model.clone()]);
            }
            options.extend(role.args_with(&[("home", &home)]));
        }
        let launch = self.bot_launch(&bot, &shells)?;
        let role_prompt = role.as_ref().map_or("", |role| role.prompt.as_str());
        let mut prompt = bot_first_prompt(&bot.name, role_prompt, &bot.purpose, &memory, &launch);
        // What the user answered while the bot was not running.
        let answered = self
            .needs_you
            .store()
            .answered(&bot.name)
            .map_err(|error| format!("Bot「{name}」への答えを読めませんでした（{error}）。"))?;
        if !answered.is_empty() {
            prompt.push('\n');
            prompt.push_str(&bot_answers_section(&answered));
        }
        // How the work it asked for went while it was not running.
        let untold =
            self.bot_work.store().untold(&bot.name).map_err(|error| {
                format!("Bot「{name}」への知らせを読めませんでした（{error}）。")
            })?;
        if !untold.is_empty() {
            prompt.push('\n');
            prompt.push_str(&bot_work_section(&untold));
        }
        // What came of what it asked other bots while it was not running.
        let consulted = self
            .bot_work
            .consults()
            .untold(&bot.name)
            .map_err(|error| {
                format!("Bot「{name}」へのほかの Bot からの答えを読めませんでした（{error}）。")
            })?;
        if !consulted.is_empty() {
            prompt.push('\n');
            prompt.push_str(&benterm_task::bot_consult_section(&consulted));
        }
        // The marked issues handed to it while it was not running.
        let handed = self
            .handed_issues
            .store()
            .untold(&bot.name)
            .map_err(|error| {
                format!("Bot「{name}」に渡す Issue を読めませんでした（{error}）。")
            })?;
        if !handed.is_empty() {
            prompt.push('\n');
            prompt.push_str(&handed_issues_section(&handed));
        }
        let env = role
            .as_ref()
            .map(|role| role.env.clone())
            .unwrap_or_default();
        let taken: Vec<String> = self.agents(cx).into_iter().map(|row| row.name).collect();
        let agent = crate::roles::free_name(&agent_name(&bot.name), &taken);
        let mut request = crate::roles::request_with_env(
            &shells,
            &env,
            agent.clone(),
            bot_command(options, &launch, &prompt),
        );
        request.cwd = Some(home);
        // The pane closes with the bot, which is started again when it is
        // next chosen.
        request.shell_after = false;
        let failed = |error: benterm_ipc::ApiError| {
            format!("Bot「{name}」を起動できませんでした（{}）。", error.message)
        };
        self.spawn_agent(request, None, &shells, window, cx)
            .map_err(failed)?;
        let pane = self
            .agents(cx)
            .into_iter()
            .find(|row| row.name == agent)
            .map(|row| row.pane)
            .ok_or_else(|| format!("Bot「{name}」は起動してすぐに終わりました。"))?;
        let face = (bot.name.clone(), self.bot_character(&bot.name));
        if let Some(view) = self.terminal_with_id(pane, cx) {
            view.update(cx, |view, _| {
                view.bot_face = Some(face);
                // Restored after a restart, the pane is a shell without
                // control, and takes nothing up.
                view.restricted = Some(benterm_session::RestrictedPane::default());
                view.own_command = true;
                view.bot = true;
            });
        }
        self.bots
            .running
            .retain(|(running, _, _)| running != &bot.name);
        self.bots
            .running
            .push((bot.name.clone(), pane, bot.lifted.clone()));
        if !answered.is_empty() {
            let ids: Vec<u64> = answered.iter().map(|ask| ask.id).collect();
            if let Err(error) = self.needs_you.store().given(&ids) {
                eprintln!(
                    "benterm: could not record that the bot {name} was given its answers: {error}"
                );
            }
        }
        if !untold.is_empty() {
            let ids: Vec<u64> = untold.iter().map(|work| work.id).collect();
            if let Err(error) = self.bot_work.store().told(&ids) {
                eprintln!("benterm: could not record that the bot {name} was told: {error}");
            }
            self.bot_work.read();
        }
        if !consulted.is_empty() {
            let ids: Vec<u64> = consulted.iter().map(|consult| consult.id).collect();
            if let Err(error) = self.bot_work.consults().told(&ids) {
                eprintln!("benterm: could not record that the bot {name} was told: {error}");
            }
        }
        if !handed.is_empty() {
            let given: Vec<(PathBuf, u64)> = handed
                .iter()
                .map(|handed| (handed.repository.clone(), handed.issue.number))
                .collect();
            if let Err(error) = self.handed_issues.store().told(&given) {
                eprintln!(
                    "benterm: could not record that the bot {name} was given its issues: {error}"
                );
            }
            self.handed_issues.read();
        }
        if !select {
            return Ok(());
        }
        if self.settings.crew_shelf() {
            self.peek(pane, window, cx);
            return Ok(());
        }
        let show = ShowAgent {
            agent: AgentTarget::Name(agent),
            select: true,
        };
        self.show_agent(&show, window, cx).map_err(failed)?;
        self.focus_selected(window, cx);
        Ok(())
    }

    /// Starts a look around of `bot` behind the window, or with a
    /// `request` a run on its schedule: Claude Code once, with the
    /// settings of [`benterm_task::look_around_settings`] and the model
    /// of its role. Gives its pane.
    pub(crate) fn start_look_around(
        &mut self,
        bot: &Bot,
        request: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<PaneId, String> {
        let name = &bot.name;
        let shells = self
            .shells
            .clone()
            .ok_or_else(|| "このウィンドウでは Bot を起動できません。".to_owned())?;
        let role = match &bot.role {
            None => None,
            Some(role) => Some(
                self.settings
                    .roles()
                    .iter()
                    .find(|found| &found.name == role)
                    .cloned()
                    .ok_or_else(|| {
                        format!(
                            "Bot「{name}」のロール「{role}」が見つかりません。ロールのファイルを確かめるか、Bot のロールを選び直してください。"
                        )
                    })?,
            ),
        };
        if let Some(role) = &role
            && role.agent != Agent::Claude
        {
            return Err(format!(
                "Bot は Claude Code でしか動かせません。Bot「{name}」のロール「{}」は {} を使います。",
                role.name,
                agent_label(role.agent)
            ));
        }
        let home = bot
            .home
            .to_str()
            .ok_or_else(|| format!("Bot「{name}」のホームフォルダーの場所を読めません。"))?
            .to_owned();
        let memory = match std::fs::read_to_string(bot.memory_path()) {
            Ok(memory) => memory,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                return Err(format!(
                    "Bot「{name}」の記憶のファイルを読めませんでした（{}）。",
                    error.kind()
                ));
            }
        };
        let asks = self
            .needs_you
            .store()
            .asks()
            .map_err(|error| format!("Bot「{name}」の質問を読めませんでした（{error}）。"))?;
        let launch = self.bot_launch(bot, &shells)?;
        let prompt = match request {
            None => benterm_task::look_around_prompt(name, &bot.purpose, &memory, &launch, &asks),
            Some(request) => {
                benterm_task::schedule_prompt(name, &bot.purpose, &memory, &launch, &asks, request)
            }
        };
        let (suffix, what) = match request {
            None => ("look", "見回り"),
            Some(_) => ("schedule", "スケジュールの実行"),
        };
        let model = role.as_ref().and_then(|role| role.model.as_deref());
        let env = role
            .as_ref()
            .map(|role| role.env.clone())
            .unwrap_or_default();
        let taken: Vec<String> = self.agents(cx).into_iter().map(|row| row.name).collect();
        let agent = crate::roles::free_name(&format!("{}-{suffix}", agent_name(name)), &taken);
        let mut request = crate::roles::request_with_env(
            &shells,
            &env,
            agent.clone(),
            benterm_task::look_around_command(model, &launch, &prompt),
        );
        request.cwd = Some(home);
        request.shell_after = false;
        self.spawn_agent(request, None, &shells, window, cx)
            .map_err(|error| {
                format!(
                    "Bot「{name}」の{what}を起動できませんでした（{}）。",
                    error.message
                )
            })?;
        let pane = self
            .agents(cx)
            .into_iter()
            .find(|row| row.name == agent)
            .map(|row| row.pane)
            .ok_or_else(|| format!("Bot「{name}」の{what}は起動してすぐに終わりました。"))?;
        let face = (bot.name.clone(), self.bot_character(&bot.name));
        if let Some(view) = self.terminal_with_id(pane, cx) {
            view.update(cx, |view, _| {
                view.bot_face = Some(face);
                view.restricted = Some(benterm_session::RestrictedPane::default());
                view.own_command = true;
                view.bot = true;
            });
        }
        Ok(pane)
    }

    /// The form of a bot, while it is open.
    pub fn bot_form(&self) -> Option<Entity<BotForm>> {
        self.bots.form.as_ref().map(|form| form.view.clone())
    }

    /// Opens the form for a new bot.
    pub fn open_new_bot_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_bot_form(None, window, cx);
    }

    /// Opens the form of the bot named `name`, or for a new bot.
    pub(crate) fn open_bot_form(
        &mut self,
        name: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bot = name.and_then(|name| self.bots.list.iter().find(|bot| bot.name == name));
        let roles = self
            .settings
            .roles()
            .iter()
            .map(|role| role.name.clone())
            .collect();
        let theme = self.settings.theme().command_palette.clone();
        let others = self
            .bots
            .list
            .iter()
            .filter(|other| Some(other.name.as_str()) != name)
            .map(|other| (other.name.clone(), other.repositories.clone()))
            .collect();
        let view = cx.new(|cx| BotForm::new(bot, roles, others, theme, cx));
        let editing = bot.map(|bot| bot.name.clone());
        // The repositories to offer are those the line that writes an
        // issue down offers, found away from the main thread.
        let (listed, workspaces) = self.local_issue_folders(cx);
        let current = self.workspace_directory(self.selected_workspace(), cx);
        let found = cx.background_spawn(async move {
            find_repositories(&listed, &workspaces, current.as_deref())
        });
        let weak = view.downgrade();
        cx.spawn(async move |_, cx| {
            let found = found.await;
            let _ = weak.update(cx, |form, cx| form.take_found(found, cx));
        })
        .detach();
        let events = cx.subscribe_in(
            &view,
            window,
            move |this, _, event, window, cx| match event {
                BotFormEvent::Submitted(values) => {
                    this.save_bot(editing.as_deref(), values.clone(), window, cx)
                }
                BotFormEvent::Delete => {
                    if let Some(name) = &editing {
                        this.ask_to_delete_bot(name.clone(), window, cx)
                    }
                }
                BotFormEvent::Cancelled => this.close_bot_form(window, cx),
                BotFormEvent::SetStopped(stopped) => {
                    if let Some(name) = &editing {
                        if *stopped {
                            this.stop_bot(name, window, cx);
                        } else {
                            this.resume_bot(name, window, cx);
                        }
                    }
                }
            },
        );
        let focus = view.read(cx).first_focus(cx);
        window.focus(&focus, cx);
        self.bots.form = Some(OpenBotForm {
            view,
            _subscription: events,
        });
        cx.notify();
    }

    /// Shows in the form of the bot named `name`, if it is open, whether
    /// the bot is stopped now.
    pub(crate) fn bot_stopped_changed(&mut self, name: &str, cx: &mut Context<Self>) {
        let stopped = self.bot_is_stopped(name);
        if let Some(form) = &self.bots.form
            && form.view.read(cx).editing.as_deref() == Some(name)
        {
            form.view
                .update(cx, |form, cx| form.set_stopped(stopped, cx));
        }
    }

    fn close_bot_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bots.form.take().is_some() {
            self.focus_selected(window, cx);
            cx.notify();
        }
    }

    fn bot_form_failed(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(form) = &self.bots.form {
            form.view.update(cx, |form, cx| form.failed(error, cx));
        }
    }

    fn save_bot(
        &mut self,
        editing: Option<&str>,
        values: BotValues,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = match editing {
            None => self.bots.store.create(values),
            Some(name) => self.bots.store.change(name, values),
        };
        self.bots.read();
        if let (Some(before), Ok(bot)) = (editing, &saved) {
            for (running, _, _) in &mut self.bots.running {
                if running == before {
                    running.clone_from(&bot.name);
                }
            }
            if before != bot.name {
                if let Err(error) = self.needs_you.store().rename_bot(before, &bot.name) {
                    eprintln!(
                        "benterm: could not give the questions of {before} to {}: {error}",
                        bot.name
                    );
                }
                self.needs_you.read();
                if let Err(error) = self.memory_history.store().rename_bot(before, &bot.name) {
                    eprintln!(
                        "benterm: could not give the memory history of {before} to {}: {error}",
                        bot.name
                    );
                }
            }
        }
        if let Ok(bot) = &saved
            && let Some(pane) = self.bot_agent(&bot.name)
            && let Some(view) = self.terminal_with_id(pane, cx)
        {
            let face = (bot.name.clone(), self.bot_character(&bot.name));
            view.update(cx, |view, cx| {
                view.bot_face = Some(face);
                cx.notify();
            });
        }
        match saved {
            Ok(_) => self.close_bot_form(window, cx),
            Err(error) => self.bot_form_failed(error_text(&error), cx),
        }
        cx.notify();
    }

    /// Asks whether the bot named `name` is deleted, and whether its
    /// memory file is kept.
    fn ask_to_delete_bot(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let memory = self
            .bots
            .list
            .iter()
            .find(|bot| bot.name == name)
            .map(|bot| bot.memory_path());
        let detail = match &memory {
            Some(memory) => format!(
                "記憶のファイル {} を残すか消すかを選んでください。残すと、同じ名前で Bot を作り直したときにその記憶を使います。消した記憶は元に戻せません。",
                memory.display()
            ),
            None => "記憶のファイルを残すか消すかを選んでください。".to_owned(),
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!("Bot「{name}」を削除しますか？"),
            Some(&detail),
            &[
                PromptButton::new(KEEP_MEMORY),
                PromptButton::new(DELETE_MEMORY),
                PromptButton::cancel(CANCEL),
            ],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let memory = match answer.await {
                Ok(0) => MemoryOnDelete::Keep,
                Ok(1) => MemoryOnDelete::Remove,
                _ => return,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let deleted = this.bots.store.delete(&name, memory);
                this.bots.read();
                if deleted.is_ok() {
                    if let Err(error) = this.needs_you.store().remove_bot(&name) {
                        eprintln!("benterm: could not forget the questions of {name}: {error}");
                    }
                    this.needs_you.read();
                    if memory == MemoryOnDelete::Remove
                        && let Err(error) = this.memory_history.store().remove_bot(&name)
                    {
                        eprintln!(
                            "benterm: could not forget the memory history of {name}: {error}"
                        );
                    }
                }
                match deleted {
                    Ok(()) => this.close_bot_form(window, cx),
                    Err(error) => this.bot_form_failed(error_text(&error), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The form floating over the top of the window, while it is open.
    pub(crate) fn bot_form_overlay(&self) -> Option<impl IntoElement> {
        let terminal_bg = self.settings.theme().terminal.background;
        self.bots.form.as_ref().map(|form| {
            div()
                .absolute()
                .inset_0()
                .child(crate::design::modal_scrim(terminal_bg))
                .child(
                    div()
                        .absolute()
                        .top(px(TOP))
                        .left_0()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(crate::browser::covers())
                        .child(form.view.clone()),
                )
        })
    }

    /// The rows the sidebar's cursor goes through for the bots.
    pub(crate) fn bot_items(&self) -> impl Iterator<Item = SidebarItem> + '_ {
        self.bots
            .list
            .iter()
            .map(|bot| SidebarItem::Bot(bot.name.clone()))
    }

    /// The Bots part of the sidebar: a heading with a button for a new
    /// bot, and a row for each.
    pub(crate) fn bots_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let title = self.section_title(SidebarSection::Bots, "BOTS", cx);
        let folded = self.section_folded(SidebarSection::Bots);
        let theme = &self.settings.theme().sidebar;
        let new = div()
            .id("bots-new")
            .debug_selector(|| "bots-new".into())
            .px(px(4.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .text_size(px(theme.font_size + 2.))
            .cursor_pointer()
            .hover(|button| {
                button
                    .bg(hsla(theme.item_hover_background))
                    .text_color(hsla(theme.item_text))
            })
            // With no bot, the tooltip says how to make one, which the
            // section does not.
            .tooltip(crate::tooltip::Tooltip::text(
                if self.bots.list.is_empty() {
                    BOTS_EMPTY_TOOLTIP
                } else {
                    "New Bot"
                },
                self.settings.theme().menu.clone(),
            ))
            .child("+")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.open_new_bot_form(window, cx)),
            );
        let waiting = self.needs_you(cx).len();
        let needs_you = div()
            .id("bots-needs-you")
            .debug_selector(|| "bots-needs-you".into())
            .px(px(4.))
            .rounded(px(crate::theme::RADIUS_CONTROL))
            .cursor_pointer()
            .when(waiting > 0, |button| {
                button.text_color(hsla(theme.session_waiting))
            })
            .hover(|button| {
                button
                    .bg(hsla(theme.item_hover_background))
                    .text_color(hsla(theme.item_text))
            })
            .child(match waiting {
                0 => "Needs You".to_owned(),
                count => format!("Needs You {count}"),
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.open_needs_you(window, cx)),
            );
        let header = div()
            .debug_selector(|| "bots-heading".into())
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .pt(px(10.))
            .pb(px(6.))
            .px(px(crate::sidebar::PADDING))
            .text_size(px(crate::theme::small_text(theme.font_size)))
            .text_color(hsla(theme.section_header_text))
            .child(title)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(4.))
                    .child(needs_you)
                    .child(new),
            );
        // What went wrong with the bots is said also while the section
        // is folded.
        let note = self.bots.notice.clone().map(|text| {
            div()
                .debug_selector(|| "bots-notice".into())
                .px(px(crate::sidebar::PADDING))
                .pb(px(8.))
                .text_size(px(crate::theme::small_text(theme.font_size)))
                .text_color(hsla(theme.item_secondary_text))
                .child(text)
        });
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let icons = self.settings.session_icons();
        // The lighter of the text and the background of the sidebar.
        let disc = if crate::design::is_light(theme.item_text) {
            theme.item_text
        } else {
            theme.background
        };
        let rows: Vec<_> = self
            .bots
            .list
            .iter()
            .filter(|_| !folded)
            .enumerate()
            .map(|(position, bot)| {
                let item = SidebarItem::Bot(bot.name.clone());
                let at = self.sidebar.at(&item);
                let character = Character::shown(bot.character.as_deref(), &bot.name);
                let name = bot.name.clone();
                let editing = bot.name.clone();
                let edit = div()
                    .id(("bot-edit", position))
                    .debug_selector(move || format!("bot-edit-{position}"))
                    .flex_none()
                    .px(px(4.))
                    .rounded(px(crate::theme::RADIUS_CONTROL))
                    .text_size(px(crate::theme::small_text(theme.font_size)))
                    .text_color(hsla(theme.item_secondary_text))
                    .cursor_pointer()
                    .hover(|button| {
                        button
                            .bg(hsla(theme.item_hover_background))
                            .text_color(hsla(theme.item_text))
                    })
                    .tooltip(crate::tooltip::Tooltip::text(
                        "Edit Bot",
                        self.settings.theme().menu.clone(),
                    ))
                    .child("Edit")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.open_bot_form(Some(&editing), window, cx)
                        }),
                    );
                let stopped = bot.stopped;
                let stopping = bot.name.clone();
                let (selector, label, tip) = if stopped {
                    ("bot-resume", "Resume", "Resume Bot")
                } else {
                    ("bot-stop", "Stop", "Stop Bot")
                };
                let stop = div()
                    .id((selector, position))
                    .debug_selector(move || format!("{selector}-{position}"))
                    .flex_none()
                    .px(px(4.))
                    .rounded(px(crate::theme::RADIUS_CONTROL))
                    .text_size(px(crate::theme::small_text(theme.font_size)))
                    .text_color(hsla(theme.item_secondary_text))
                    .cursor_pointer()
                    .hover(|button| {
                        button
                            .bg(hsla(theme.item_hover_background))
                            .text_color(hsla(theme.item_text))
                    })
                    .tooltip(crate::tooltip::Tooltip::text(
                        tip,
                        self.settings.theme().menu.clone(),
                    ))
                    .child(label)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            if stopped {
                                this.resume_bot(&stopping, window, cx);
                            } else {
                                this.stop_bot(&stopping, window, cx);
                            }
                        }),
                    );
                let stopped_badge = stopped.then(|| {
                    div()
                        .debug_selector(move || format!("bot-stopped-{position}"))
                        .flex_none()
                        .px(px(5.))
                        .rounded(px(crate::theme::RADIUS_CONTROL))
                        .text_size(px(crate::theme::small_text(theme.font_size)))
                        .bg(crate::design::with_alpha(theme.item_secondary_text, 0.18))
                        .text_color(hsla(theme.item_secondary_text))
                        .child("Stopped")
                });
                let of = bot.name.clone();
                let history = div()
                    .id(("bot-history", position))
                    .debug_selector(move || format!("bot-history-{position}"))
                    .flex_none()
                    .px(px(4.))
                    .rounded(px(crate::theme::RADIUS_CONTROL))
                    .text_size(px(crate::theme::small_text(theme.font_size)))
                    .text_color(hsla(theme.item_secondary_text))
                    .cursor_pointer()
                    .hover(|button| {
                        button
                            .bg(hsla(theme.item_hover_background))
                            .text_color(hsla(theme.item_text))
                    })
                    .tooltip(crate::tooltip::Tooltip::text(
                        "Memory History",
                        self.settings.theme().menu.clone(),
                    ))
                    .child("History")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.open_memory_history(&of, window, cx)
                        }),
                    );
                let count = self.bot_needs_you_count(&bot.name, cx);
                let count = (count > 0).then(|| {
                    div()
                        .debug_selector(move || format!("bot-needs-{position}"))
                        .flex_none()
                        .px(px(5.))
                        .rounded(px(crate::theme::RADIUS_CONTROL))
                        .text_size(px(crate::theme::small_text(theme.font_size)))
                        .bg(crate::design::with_alpha(theme.session_waiting, 0.18))
                        .text_color(hsla(theme.session_waiting))
                        .child(format!("Needs You {count}"))
                });
                let repositories = if bot.repositories.is_empty() {
                    "受け持つリポジトリなし".to_owned()
                } else {
                    bot.repositories
                        .iter()
                        .map(|path| crate::sidebar::directory_label(path, home.as_deref()))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                div()
                    .id(("bot", position))
                    .debug_selector(move || format!("bot-{position}"))
                    .child(self.sidebar.drawn_at(item))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(crate::theme::RADIUS_CARD))
                    .py(px(6.))
                    .px(px(crate::sidebar::PADDING - 6.))
                    .cursor_pointer()
                    .map(|row| {
                        if at {
                            row.bg(hsla(theme.item_hover_background))
                        } else {
                            row.hover(|row| row.bg(hsla(theme.item_hover_background)))
                        }
                    })
                    .child(if icons {
                        // A light disc behind the picture, also in a dark
                        // theme, and round, which tells a bot from a
                        // session.
                        div()
                            .debug_selector(move || format!("bot-frame-{position}"))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(crate::character::SIDE))
                            .rounded_full()
                            .bg(hsla(disc))
                            .border(px(BOT_DISC_BORDER))
                            .border_color(hsla(theme.border))
                            .child(
                                crate::character::picture(
                                    character,
                                    crate::character::SIDE - 2. * BOT_DISC_INSET,
                                )
                                .debug_selector(move || {
                                    format!("bot-character-{position}-{}", character.name())
                                }),
                            )
                    } else {
                        crate::character::picture(character, crate::character::SIDE).debug_selector(
                            move || format!("bot-character-{position}-{}", character.name()),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(hsla(theme.item_text))
                                            .child(bot.name.clone()),
                                    )
                                    .children(stopped_badge)
                                    .children(count)
                                    .child(history)
                                    .child(stop)
                                    .child(edit),
                            )
                            .child(
                                div()
                                    .mt(px(2.))
                                    .truncate()
                                    .text_size(px(crate::theme::small_text(theme.font_size)))
                                    .text_color(hsla(theme.item_secondary_text))
                                    .child(repositories),
                            ),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| this.open_bot(&name, window, cx)),
                    )
            })
            .collect();
        div()
            .id("bots-section")
            .flex()
            .flex_col()
            .flex_none()
            .child(header)
            .children(note)
            .when(!rows.is_empty(), |section| {
                section.child(
                    div()
                        .id("bot-list")
                        .debug_selector(|| "bot-list".into())
                        .px(px(6.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .max_h(px(240.))
                        .overflow_y_scroll()
                        .children(rows),
                )
            })
    }
}
