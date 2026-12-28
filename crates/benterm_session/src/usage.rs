//! The tokens the agents used, as their transcripts count them, and the
//! limits of Codex as its transcripts last had them.
//!
//! The transcripts are found as [`crate::past`] finds them, and read the
//! same way: only read, of the newest [`LIMITS`]`.max_files`, the first
//! [`LIMITS`]`.head_bytes` and the last [`LIMITS`]`.tail_bytes`. Nothing
//! here writes, moves or copies them.
//!
//! Of a transcript only the counts are taken. Of Claude Code, the
//! `cost-state` lines, with the running sum of the conversation and its
//! cost, and the `usage` of its answers; of Codex, the `token_count`
//! lines, with the running sum and the limits. A line is taken apart only
//! when it may be one of those, and then only into its counts: what the
//! conversation says is skipped over, not kept.
//!
//! A cost is shown as the transcript has it; nothing here prices tokens.

use std::collections::{HashMap, HashSet};
use std::ops::AddAssign;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Deserialize;

use crate::format::{Agent, Conversation};
use crate::past::{self, Limits, MAX_SHOWN, Part, Roots, clean, shown_time};

/// How much is read: the newest 500 transcripts, and of each the first
/// 128 KiB and the last 256 KiB, where the running sums are.
pub const LIMITS: Limits = Limits {
    max_files: 500,
    head_bytes: 128 * 1024,
    tail_bytes: 256 * 1024,
};

/// Tokens of the four kinds the agents count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    /// The input that was not read from the cache.
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
}

impl Tokens {
    pub fn total(&self) -> u64 {
        self.input
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_write)
            .saturating_add(self.output)
    }
}

impl AddAssign for Tokens {
    fn add_assign(&mut self, other: Self) {
        self.input = self.input.saturating_add(other.input);
        self.cache_read = self.cache_read.saturating_add(other.cache_read);
        self.cache_write = self.cache_write.saturating_add(other.cache_write);
        self.output = self.output.saturating_add(other.output);
    }
}

/// What a conversation used.
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationUsage {
    pub conversation: Conversation,
    /// When the transcript was last written to, in milliseconds since
    /// 1970.
    pub last_ms: u64,
    pub tokens: Tokens,
    /// The cost in dollars the transcript has for the whole conversation,
    /// when it has one for all of it.
    pub cost_usd: Option<f64>,
    /// Whether a part of the transcript the counts may be in was not
    /// read, so the counts may be short.
    pub partial: bool,
}

/// A window of a limit of Codex.
#[derive(Clone, Debug, PartialEq)]
pub struct LimitWindow {
    pub used_percent: f64,
    pub window_minutes: Option<u64>,
    /// When the window starts again, in milliseconds since 1970.
    pub resets_at_ms: Option<u64>,
}

impl LimitWindow {
    /// Whether the window has started again by `now_ms`, so what was used
    /// of it is no longer what it says.
    pub fn has_reset(&self, now_ms: u64) -> bool {
        self.resets_at_ms.is_some_and(|at| at <= now_ms)
    }
}

/// A limit of Codex as a transcript last had it.
#[derive(Clone, Debug, PartialEq)]
pub struct CodexLimit {
    /// The name Codex gives the limit, without control characters.
    pub name: String,
    /// When the numbers were written, in milliseconds since 1970.
    pub recorded_ms: u64,
    /// The shorter window.
    pub primary: Option<LimitWindow>,
    /// The longer window.
    pub secondary: Option<LimitWindow>,
}

/// What [`read`] read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    /// The conversations with counts, the newest first.
    pub conversations: Vec<ConversationUsage>,
    /// The newest of each limit of Codex, by name.
    pub limits: Vec<CodexLimit>,
    /// How many transcripts were not read, being older than those.
    pub left_out: usize,
    /// How many transcripts were too long to be read whole and may have
    /// counts in the part not read.
    pub cut: usize,
    /// How many transcripts could not be read.
    pub unreadable: usize,
}

/// The usage of the transcripts under `roots`. `None` once `stop` is set.
pub fn read(roots: &Roots, limits: Limits, stop: &AtomicBool) -> Option<Usage> {
    let stopped = || stop.load(Ordering::Relaxed);
    let mut candidates = past::candidates(roots);
    if stopped() {
        return None;
    }
    let mut usage = Usage {
        left_out: candidates.len().saturating_sub(limits.max_files),
        ..Usage::default()
    };
    candidates.truncate(limits.max_files);
    let mut newest_limits: HashMap<String, CodexLimit> = HashMap::new();
    for candidate in candidates {
        if stopped() {
            return None;
        }
        let agent = candidate.conversation.agent;
        let mut reading = Reading::default();
        let read = past::read_raw_lines(&candidate.path, limits, |part, line| {
            if reads_lines_of(agent, line) {
                match agent {
                    Agent::Codex => reading.codex_line(part, line),
                    _ => reading.claude_line(part, line),
                }
            }
        });
        let Ok(whole) = read else {
            usage.unreadable += 1;
            continue;
        };
        for limit in reading.limits.drain(..) {
            match newest_limits.get(&limit.name) {
                Some(kept) if kept.recorded_ms >= limit.recorded_ms => {}
                _ => {
                    newest_limits.insert(limit.name.clone(), limit);
                }
            }
        }
        if let Some(read) = reading.into_usage(candidate.conversation, candidate.modified_ms, whole)
        {
            usage.cut += usize::from(read.partial);
            usage.conversations.push(read);
        }
    }
    usage.limits = newest_limits.into_values().collect();
    usage.limits.sort_by(|a, b| a.name.cmp(&b.name));
    Some(usage)
}

/// Whether a line of a transcript of `agent` may have counts, and so is
/// taken apart. The others are not.
pub fn reads_lines_of(agent: Agent, line: &[u8]) -> bool {
    let has = |word: &[u8]| line.windows(word.len()).any(|w| w == word);
    match agent {
        Agent::Codex => has(b"\"token_count\""),
        _ => has(b"\"cost-state\"") || has(b"\"usage\""),
    }
}

/// The tokens of a day and an agent.
#[derive(Clone, Debug, PartialEq)]
pub struct DayUsage {
    /// The day, as `2026-12-24`.
    pub day: String,
    pub agent: Agent,
    /// How many conversations were last written to on the day.
    pub conversations: usize,
    pub tokens: Tokens,
    /// The sum of the costs, when each of the conversations has one.
    pub cost_usd: Option<f64>,
    /// Whether the counts of one of the conversations may be short.
    pub partial: bool,
}

/// The usage of `conversations` by the day each was last written to, on a
/// clock `utc_offset` seconds ahead of UTC, and by agent: the newest day
/// first, and in a day Claude Code before Codex.
pub fn days(conversations: &[ConversationUsage], utc_offset: i64) -> Vec<DayUsage> {
    let mut days: Vec<DayUsage> = Vec::new();
    for conversation in conversations {
        let time = shown_time(conversation.last_ms, utc_offset);
        let day = time.get(..10).unwrap_or(&time).to_owned();
        let agent = conversation.conversation.agent;
        let at = match days.iter().position(|d| d.day == day && d.agent == agent) {
            Some(at) => at,
            None => {
                days.push(DayUsage {
                    day,
                    agent,
                    conversations: 0,
                    tokens: Tokens::default(),
                    cost_usd: Some(0.0),
                    partial: false,
                });
                days.len() - 1
            }
        };
        let shown = &mut days[at];
        shown.conversations += 1;
        shown.tokens += conversation.tokens;
        shown.cost_usd = shown
            .cost_usd
            .zip(conversation.cost_usd)
            .map(|(a, b)| a + b);
        shown.partial |= conversation.partial;
    }
    let order = |agent: Agent| match agent {
        Agent::Claude => 0,
        Agent::Codex => 1,
        Agent::Antigravity => 2,
    };
    days.sort_by(|a, b| {
        b.day
            .cmp(&a.day)
            .then_with(|| order(a.agent).cmp(&order(b.agent)))
    });
    days
}

/// A line of Claude Code, of which only these are taken apart.
#[derive(Deserialize)]
struct ClaudeLine {
    #[serde(rename = "type")]
    kind: Option<String>,
    message: Option<ClaudeMessage>,
    #[serde(rename = "modelUsage")]
    model_usage: Option<HashMap<String, ClaudeModelUsage>>,
    #[serde(rename = "totalCostUSD")]
    total_cost_usd: Option<f64>,
    #[serde(rename = "hasUnknownModelCost")]
    has_unknown_model_cost: Option<bool>,
}

#[derive(Deserialize)]
struct ClaudeMessage {
    id: Option<String>,
    usage: Option<ClaudeAnswerUsage>,
}

#[derive(Deserialize)]
struct ClaudeAnswerUsage {
    input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeModelUsage {
    input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

/// A line of Codex, of which only these are taken apart.
#[derive(Deserialize)]
struct CodexLine {
    timestamp: Option<String>,
    payload: Option<CodexPayload>,
}

#[derive(Deserialize)]
struct CodexPayload {
    #[serde(rename = "type")]
    kind: Option<String>,
    info: Option<CodexInfo>,
    rate_limits: Option<CodexRateLimits>,
}

#[derive(Deserialize)]
struct CodexInfo {
    total_token_usage: Option<CodexTokens>,
}

#[derive(Deserialize)]
struct CodexTokens {
    /// With the cached input in it.
    input_tokens: Option<u64>,
    cached_input_tokens: Option<u64>,
    cache_write_input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct CodexRateLimits {
    limit_id: Option<String>,
    primary: Option<CodexWindow>,
    secondary: Option<CodexWindow>,
}

#[derive(Deserialize)]
struct CodexWindow {
    used_percent: f64,
    window_minutes: Option<u64>,
    /// In seconds since 1970.
    resets_at: Option<u64>,
}

impl CodexWindow {
    fn shown(self) -> LimitWindow {
        LimitWindow {
            used_percent: self.used_percent,
            window_minutes: self.window_minutes,
            resets_at_ms: self.resets_at.map(|at| at.saturating_mul(1000)),
        }
    }
}

/// The running sum of a transcript and where it was read.
struct Sum {
    tokens: Tokens,
    cost_usd: Option<f64>,
    part: Part,
}

/// What has been read of a transcript.
#[derive(Default)]
struct Reading {
    /// The last running sum.
    sum: Option<Sum>,
    /// The answers of Claude Code after the last running sum, once each.
    answers: Tokens,
    seen: HashSet<String>,
    /// Whether an answer of Claude Code was read after the last running
    /// sum.
    answered_after: bool,
    limits: Vec<CodexLimit>,
}

impl Reading {
    fn claude_line(&mut self, part: Part, line: &[u8]) {
        let Ok(line) = serde_json::from_slice::<ClaudeLine>(line) else {
            return;
        };
        match line.kind.as_deref() {
            Some("cost-state") => {
                let Some(models) = line.model_usage else {
                    return;
                };
                let mut tokens = Tokens::default();
                for model in models.into_values() {
                    tokens += Tokens {
                        input: model.input_tokens.unwrap_or(0),
                        cache_read: model.cache_read_input_tokens.unwrap_or(0),
                        cache_write: model.cache_creation_input_tokens.unwrap_or(0),
                        output: model.output_tokens.unwrap_or(0),
                    };
                }
                let known = line.has_unknown_model_cost == Some(false);
                self.sum = Some(Sum {
                    tokens,
                    cost_usd: line.total_cost_usd.filter(|cost| known && cost.is_finite()),
                    part,
                });
                // The sum has the answers before it.
                self.answers = Tokens::default();
                self.seen.clear();
                self.answered_after = false;
            }
            Some("assistant") => {
                let Some(message) = line.message else { return };
                let (Some(id), Some(usage)) = (message.id, message.usage) else {
                    return;
                };
                // Each part of a message is a line with the usage of the
                // whole message.
                if !self.seen.insert(id) {
                    return;
                }
                self.answered_after = true;
                self.answers += Tokens {
                    input: usage.input_tokens.unwrap_or(0),
                    cache_read: usage.cache_read_input_tokens.unwrap_or(0),
                    cache_write: usage.cache_creation_input_tokens.unwrap_or(0),
                    output: usage.output_tokens.unwrap_or(0),
                };
            }
            _ => {}
        }
    }

    fn codex_line(&mut self, part: Part, line: &[u8]) {
        let Ok(line) = serde_json::from_slice::<CodexLine>(line) else {
            return;
        };
        let Some(payload) = line.payload else { return };
        if payload.kind.as_deref() != Some("token_count") {
            return;
        }
        if let Some(tokens) = payload.info.and_then(|info| info.total_token_usage) {
            let cache_read = tokens.cached_input_tokens.unwrap_or(0);
            let cache_write = tokens.cache_write_input_tokens.unwrap_or(0);
            self.sum = Some(Sum {
                tokens: Tokens {
                    input: tokens
                        .input_tokens
                        .unwrap_or(0)
                        .saturating_sub(cache_read)
                        .saturating_sub(cache_write),
                    cache_read,
                    cache_write,
                    output: tokens.output_tokens.unwrap_or(0),
                },
                cost_usd: None,
                part,
            });
        }
        let recorded_ms = line.timestamp.as_deref().and_then(utc_millis);
        if let (Some(limits), Some(recorded_ms)) = (payload.rate_limits, recorded_ms) {
            let name = clean(limits.limit_id.as_deref().unwrap_or("codex"), MAX_SHOWN);
            let primary = limits.primary.map(CodexWindow::shown);
            let secondary = limits.secondary.map(CodexWindow::shown);
            if primary.is_some() || secondary.is_some() {
                self.limits.retain(|limit| limit.name != name);
                self.limits.push(CodexLimit {
                    name,
                    recorded_ms,
                    primary,
                    secondary,
                });
            }
        }
    }

    /// What the conversation used, if its transcript counts any.
    fn into_usage(
        self,
        conversation: Conversation,
        last_ms: u64,
        whole: bool,
    ) -> Option<ConversationUsage> {
        let (mut tokens, mut cost_usd, sum_part) = match self.sum {
            Some(sum) => (sum.tokens, sum.cost_usd, Some(sum.part)),
            None if self.answered_after => (Tokens::default(), None, None),
            None => return None,
        };
        tokens += self.answers;
        if self.answered_after {
            cost_usd = None;
        }
        // A sum at the end of a cut transcript has all before it; one at
        // its start, or answers without one, may not.
        let partial = !whole && sum_part != Some(Part::End);
        if partial {
            cost_usd = None;
        }
        Some(ConversationUsage {
            conversation,
            last_ms,
            tokens,
            cost_usd,
            partial,
        })
    }
}

/// The milliseconds since 1970 of a time of UTC written as
/// `2026-12-24T10:30:00.123Z`, the fraction left out or of any length.
fn utc_millis(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    let number = |range: std::ops::Range<usize>| -> Option<i64> {
        let digits = text.get(range)?;
        digits
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| digits.parse().ok())?
    };
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || *bytes.last()? != b'Z'
    {
        return None;
    }
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    if second > 60 {
        return None;
    }
    let fraction = text.get(19..text.len() - 1)?;
    let millis = match fraction.strip_prefix('.') {
        None if fraction.is_empty() => 0,
        Some(digits) if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => {
            let mut millis = 0;
            for (at, b) in digits.bytes().take(3).enumerate() {
                millis += i64::from(b - b'0') * 10_i64.pow(2 - at as u32);
            }
            millis
        }
        _ => return None,
    };
    // From the date to the days since 1970, as Howard Hinnant shows.
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let shifted_month = (month + 9) % 12;
    let of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let of_era_days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    let days = era * 146_097 + of_era_days - 719_468;
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second;
    u64::try_from(seconds * 1000 + millis).ok()
}

#[cfg(test)]
mod tests {
    use super::utc_millis;

    #[test]
    fn times_of_utc_are_read() {
        assert_eq!(utc_millis("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            utc_millis("2027-01-15T08:00:00.000Z"),
            Some(1_800_000_000_000)
        );
        assert_eq!(
            utc_millis("2027-01-15T07:30:00.5Z"),
            Some(1_799_998_200_500)
        );
        assert_eq!(
            utc_millis("2024-02-29T12:00:00.123456Z"),
            Some(1_709_208_000_123)
        );
        for broken in [
            "",
            "2027-01-15 08:00:00Z",
            "2027-01-15T08:00:00",
            "2027-13-15T08:00:00Z",
            "2027-01-15T08:00:00.Z",
            "2027-01-15T08:00:00+09:00",
            "２０２7-01-15T08:00:00Z",
        ] {
            assert_eq!(utc_millis(broken), None, "{broken}");
        }
    }
}
