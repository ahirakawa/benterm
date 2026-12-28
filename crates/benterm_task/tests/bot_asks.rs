//! The questions bots ask with `benterm bot ask`: kept beside the session
//! file, still there after a restart, at most five to an ask and eight
//! choices to a question, and answered by the user with a choice or in
//! their own words. An answer stays until the bot has been given it.

use std::path::PathBuf;

use benterm_task::{
    BOT_ASKS_LIMIT, BOT_OPTIONS_LIMIT, BOT_QUESTIONS_LIMIT, BotAskError, BotAsks, BotQuestion,
    bot_answers_line, bot_answers_section, bot_asks_path_beside,
};

struct Place {
    _dir: tempfile::TempDir,
    session: PathBuf,
}

impl Place {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let session = dir.path().join("state/session.json");
        Self { _dir: dir, session }
    }

    /// The store as an app that has just started has it.
    fn store(&self) -> BotAsks {
        BotAsks::open(Some(&bot_asks_path_beside(&self.session)))
    }
}

fn question(text: &str, options: &[&str]) -> BotQuestion {
    BotQuestion {
        text: text.into(),
        options: options.iter().map(|option| (*option).to_owned()).collect(),
    }
}

#[test]
fn an_ask_is_kept_with_its_bot_questions_and_choices_after_a_restart() {
    let place = Place::new();
    let id = place
        .store()
        .ask(
            "keeper",
            vec![
                question("どちらで直しますか", &["A", "B"]),
                question("期限はありますか", &[]),
            ],
        )
        .unwrap();

    let asks = place.store().asks().unwrap();
    assert_eq!(asks.len(), 1);
    let ask = &asks[0];
    assert_eq!(ask.id, id);
    assert_eq!(ask.bot, "keeper");
    assert_eq!(
        ask.questions[0],
        question("どちらで直しますか", &["A", "B"])
    );
    assert_eq!(ask.questions[1], question("期限はありますか", &[]));
    assert!(ask.asked_at_ms > 0);
    assert_eq!(ask.answers, None);
}

#[test]
fn an_ask_has_one_to_five_questions_of_at_most_eight_choices() {
    let place = Place::new();
    let store = place.store();
    assert_eq!(BOT_QUESTIONS_LIMIT, 5);
    assert_eq!(BOT_OPTIONS_LIMIT, 8);

    assert_eq!(store.ask("keeper", vec![]), Err(BotAskError::NoQuestion));
    let six = (0..6).map(|n| question(&format!("q{n}"), &[])).collect();
    assert_eq!(store.ask("keeper", six), Err(BotAskError::TooManyQuestions));
    let nine: Vec<String> = (0..9).map(|n| format!("o{n}")).collect();
    let nine: Vec<&str> = nine.iter().map(String::as_str).collect();
    assert_eq!(
        store.ask("keeper", vec![question("ok", &[]), question("q", &nine)]),
        Err(BotAskError::TooManyOptions(1))
    );
    assert_eq!(
        store.ask("keeper", vec![question("  ", &["A"])]),
        Err(BotAskError::EmptyQuestion(0))
    );
    assert_eq!(
        store.ask("keeper", vec![question("q", &["A", " "])]),
        Err(BotAskError::EmptyOption(0))
    );
    assert!(store.asks().unwrap().is_empty(), "nothing was kept");

    let five = (0..5)
        .map(|n| question(&format!("q{n}"), &nine[..8]))
        .collect();
    store.ask("keeper", five).unwrap();
}

#[test]
fn a_bot_waits_with_a_limited_number_of_asks() {
    let place = Place::new();
    let store = place.store();
    for _ in 0..BOT_ASKS_LIMIT {
        store.ask("keeper", vec![question("q", &[])]).unwrap();
    }
    assert_eq!(
        store.ask("keeper", vec![question("q", &[])]),
        Err(BotAskError::TooManyAsks)
    );
    store.ask("watcher", vec![question("q", &[])]).unwrap();
}

#[test]
fn an_answer_is_kept_until_the_bot_is_given_it() {
    let place = Place::new();
    let store = place.store();
    let id = store
        .ask(
            "keeper",
            vec![question("どちらで", &["A", "B"]), question("期限は", &[])],
        )
        .unwrap();
    assert_eq!(
        store.answer(id, vec!["A".into()]),
        Err(BotAskError::WrongAnswers)
    );
    assert_eq!(
        store.answer(id, vec!["A".into(), " ".into()]),
        Err(BotAskError::WrongAnswers)
    );
    store
        .answer(id, vec!["A".into(), "来週まで".into()])
        .unwrap();
    assert_eq!(
        store.answer(id, vec!["B".into(), "x".into()]),
        Err(BotAskError::Answered(id))
    );

    let asks = place.store().asks().unwrap();
    assert_eq!(
        asks[0].answers.as_deref(),
        Some(&["A".to_owned(), "来週まで".to_owned()][..])
    );
    let answered = place.store().answered("keeper").unwrap();
    assert_eq!(answered.len(), 1);
    assert!(place.store().answered("watcher").unwrap().is_empty());

    place.store().given(&[id]).unwrap();
    assert!(place.store().asks().unwrap().is_empty());
    assert_eq!(
        place.store().answer(id, vec!["A".into(), "x".into()]),
        Err(BotAskError::NoAsk(id))
    );
}

#[test]
fn the_asks_of_a_bot_follow_its_name_and_go_with_it() {
    let place = Place::new();
    let store = place.store();
    store.ask("keeper", vec![question("q", &[])]).unwrap();
    store.ask("watcher", vec![question("q", &[])]).unwrap();
    store.rename_bot("keeper", "guard").unwrap();
    let bots: Vec<String> = store.asks().unwrap().into_iter().map(|a| a.bot).collect();
    assert_eq!(bots, ["guard", "watcher"]);
    store.remove_bot("guard").unwrap();
    let bots: Vec<String> = store.asks().unwrap().into_iter().map(|a| a.bot).collect();
    assert_eq!(bots, ["watcher"]);
}

#[test]
fn the_answers_are_told_on_one_line_and_in_a_part_of_the_first_message() {
    let place = Place::new();
    let store = place.store();
    let id = store
        .ask(
            "keeper",
            vec![
                question("どちらで\n直しますか", &["A", "B"]),
                question("期限は", &[]),
            ],
        )
        .unwrap();
    store
        .answer(id, vec!["A".into(), "来週\nまで".into()])
        .unwrap();
    let asks = store.answered("keeper").unwrap();

    let line = bot_answers_line(&asks[0]);
    assert!(!line.contains('\n'), "{line}");
    assert!(line.contains("どちらで 直しますか"), "{line}");
    assert!(line.contains("A"), "{line}");
    assert!(line.contains("来週 まで"), "{line}");

    let part = bot_answers_section(&asks);
    assert!(part.starts_with("## "), "{part}");
    assert!(part.contains(&line), "{part}");
    assert_eq!(bot_answers_section(&[]), "");
}
