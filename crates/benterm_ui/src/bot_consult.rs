//! `bot.consult` and `bot.answer` in the window: a bot whose form lifted
//! it asks another bot that runs to look into something, and that bot
//! answers. The request is given to the other bot's terminal, and the
//! answer to the asker's, each when the bot takes text; an asker that is
//! not running is told in its first message. Nothing of the other bot's
//! record, constraints or memory is touched.
//!
//! The app takes a consult only from the pane of a bot that runs, so a
//! look around, which runs in a pane of its own, asks no bot. A bot the
//! user has stopped neither asks nor is asked.

use benterm_ipc::{AnswerBot, AnswerTaken, ApiError, ConsultBot, ConsultTaken, ErrorCode};
use benterm_layout::PaneId;
use benterm_task::{Bot, BotConstraint, bot_consult_message};
use gpui::Context;

use crate::BentermWindow;

fn forbidden(message: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::Forbidden, message)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

impl BentermWindow {
    /// The bot whose agent runs in the pane `pane`.
    fn running_bot_at(&self, pane: u64) -> Option<Bot> {
        self.bots()
            .iter()
            .find(|bot| self.bot_agent(&bot.name).is_some_and(|at| at.get() == pane))
            .cloned()
    }

    /// `bot.consult`: keeps what the bot in the pane of the request asks
    /// the bot it names, and gives it to that bot. Refused unless the
    /// asker's form lifted that, the other bot runs, and the user has not
    /// stopped all work.
    pub(crate) fn consult_bot(
        &mut self,
        request: ConsultBot,
        cx: &mut Context<Self>,
    ) -> Result<ConsultTaken, ApiError> {
        let pane = request.pane.get();
        let asker = self.running_bot_at(pane).ok_or_else(|| {
            forbidden(format!(
                "pane {pane} is not the pane of a bot; only a bot consults another"
            ))
        })?;
        if !self.bot_lifts(&asker, BotConstraint::AskBots) {
            return Err(forbidden(format!(
                "the form of the bot {} has not lifted the asking of other bots, or it has not \
                 started since",
                asker.name
            )));
        }
        if self.bot_work.is_stopped() {
            return Err(forbidden(
                "the user has stopped all work of the bots; no bot is consulted until they \
                 resume it",
            ));
        }
        if asker.stopped {
            return Err(forbidden(format!(
                "the user has stopped the bot {}; it consults no bot until they resume it",
                asker.name
            )));
        }
        if self.bot_is_stopped(&request.bot) {
            return Err(forbidden(format!(
                "the user has stopped the bot {}; no bot consults it until they resume it",
                request.bot
            )));
        }
        if request.bot == asker.name {
            return Err(forbidden("a bot does not consult itself"));
        }
        if !self.bots().iter().any(|bot| bot.name == request.bot) {
            return Err(forbidden(format!("there is no bot {}", request.bot)));
        }
        if self.bot_agent(&request.bot).is_none() {
            return Err(forbidden(format!(
                "the bot {} is not running; a bot consults only a bot that runs",
                request.bot
            )));
        }
        let consult = self
            .bot_work
            .consults()
            .ask(&asker.name, &request.bot, &request.request, now_ms())
            .map_err(|error| forbidden(error.to_string()))?;
        self.deliver_consults(cx);
        Ok(ConsultTaken { id: consult.id })
    }

    /// `bot.answer`: the bot in the pane of the request answers the
    /// consult asked of it, once, and the asker is told.
    pub(crate) fn answer_bot(
        &mut self,
        request: AnswerBot,
        cx: &mut Context<Self>,
    ) -> Result<AnswerTaken, ApiError> {
        let pane = request.pane.get();
        let bot = self.running_bot_at(pane).ok_or_else(|| {
            forbidden(format!(
                "pane {pane} is not the pane of a bot; only the bot asked answers"
            ))
        })?;
        self.bot_work
            .consults()
            .answer(&bot.name, request.id, &request.answer, now_ms())
            .map_err(|error| forbidden(error.to_string()))?;
        self.tell_consult_askers(cx);
        Ok(AnswerTaken {})
    }

    /// Gives each bot asked that runs and takes text the requests it has
    /// not been given. One that is working is given them on a later look.
    pub(crate) fn deliver_consults(&mut self, cx: &mut Context<Self>) {
        let undelivered = match self.bot_work.consults().undelivered() {
            Ok(undelivered) => undelivered,
            Err(error) => {
                eprintln!("benterm: could not read the consults of the bots: {error}");
                return;
            }
        };
        let mut delivered = Vec::new();
        for consult in undelivered {
            let Some(pane) = self.bot_agent(&consult.to) else {
                continue;
            };
            if self
                .reply_to_session(pane, &bot_consult_message(&consult), cx)
                .is_ok()
            {
                delivered.push(consult.id);
            }
        }
        if !delivered.is_empty()
            && let Err(error) = self.bot_work.consults().delivered(&delivered)
        {
            eprintln!("benterm: could not record that the bots were given the consults: {error}");
        }
    }

    /// Tells each bot that asked, runs and takes text what came of its
    /// consults. One that does not run is told in its first message.
    pub(crate) fn tell_consult_askers(&mut self, cx: &mut Context<Self>) {
        let consults = match self.bot_work.consults().consults() {
            Ok(consults) => consults,
            Err(error) => {
                eprintln!("benterm: could not read the consults of the bots: {error}");
                return;
            }
        };
        let mut told = Vec::new();
        for consult in consults {
            let Some(news) = &consult.untold else {
                continue;
            };
            let Some(pane) = self.bot_agent(&consult.from) else {
                continue;
            };
            if self.reply_to_session(pane, news, cx).is_ok() {
                told.push(consult.id);
            }
        }
        if !told.is_empty()
            && let Err(error) = self.bot_work.consults().told(&told)
        {
            eprintln!("benterm: could not record that the bots were told: {error}");
        }
    }

    /// The terminal `pane` has ended: if it was a bot's, the consults
    /// asked of it that wait for an answer are cancelled, and their
    /// askers told.
    pub(crate) fn consults_of_closed(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        let Some(name) = self.bot_in(pane) else {
            return;
        };
        match self
            .bot_work
            .consults()
            .cancel_to(&name, &format!("Bot「{name}」が閉じました。"))
        {
            Ok(cancelled) if !cancelled.is_empty() => self.tell_consult_askers(cx),
            Ok(_) => {}
            Err(error) => {
                eprintln!("benterm: could not cancel the consults to the bot {name}: {error}")
            }
        }
    }
}
