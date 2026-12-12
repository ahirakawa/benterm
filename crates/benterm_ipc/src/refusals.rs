//! The log of the requests the socket API refused for lack of
//! permission: one line per refusal, with the time, the method, why it
//! was refused and the pane the credential belongs to. A refused client
//! chooses its credential, its parameters and its text, so none of them
//! is written, and a client that is refused in a loop fills the log no
//! faster than [`MAX_RECORDS`] lines a minute.

use std::io::Write;
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::protocol::PaneId;

/// Why a request was refused for lack of permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RefusalReason {
    /// The request came with no credential.
    NoCredential,
    /// The credential is none the app gave, or was revoked long ago.
    UnknownCredential,
    /// The credential was of a pane that has closed.
    ClosedPane,
    /// The credential is of a pane whose program the app had yet to
    /// tell, and it did not in time.
    ProcessNotTold,
    /// The credential of a pane came from a process the pane's program
    /// did not start.
    NotThePanesProcess,
    /// The credential of a pane came from a process the app could not
    /// tell apart.
    ProcessUnknown,
    /// A pane credential that is bound to no pane.
    NotBoundToPane,
    /// A pane credential for a method that needs control.
    NeedsControl,
    /// A pane credential used to act for another pane.
    ForAnotherPane,
    /// A pane without control sending to an agent other than its peers.
    OutsideItsPeers,
    /// A message to a peer that the two agents were not both started to
    /// allow.
    PeerNotAllowed,
}

impl RefusalReason {
    /// How the log tells the reason.
    pub fn text(self) -> &'static str {
        match self {
            Self::NoCredential => "no credential",
            Self::UnknownCredential => "a credential the app does not know",
            Self::ClosedPane => "a credential of a closed pane",
            Self::ProcessNotTold => "a pane credential before the app told the pane's process",
            Self::NotThePanesProcess => "a pane credential from a process the pane did not start",
            Self::ProcessUnknown => "a pane credential from a process the app could not tell",
            Self::NotBoundToPane => "a pane credential bound to no pane",
            Self::NeedsControl => "a pane credential for a method that needs control",
            Self::ForAnotherPane => "a pane credential acting for another pane",
            Self::OutsideItsPeers => "a pane without control sending outside its peers",
            Self::PeerNotAllowed => "a message to a peer that the agents did not both allow",
        }
    }
}

/// Where the lines of the log go.
pub type RefusalSink = Arc<dyn Fn(&str) + Send + Sync>;

/// The most lines the log writes in [`WINDOW`].
pub const MAX_RECORDS: u32 = 10;

const WINDOW: Duration = Duration::from_secs(60);

/// How many lines the log wrote in the window that is running.
#[derive(Default)]
struct Window {
    started: Option<Instant>,
    written: u32,
    /// The refusals left out since the last line written.
    left_out: u64,
}

/// Writes refusals to its sink, the app's standard error unless told
/// otherwise, as the app's other messages. At most [`MAX_RECORDS`] lines
/// are written in a minute from the first of them; the refusals over
/// that are only counted, and the count is told with the next line.
pub(crate) struct RefusalLog {
    sink: Mutex<RefusalSink>,
    window: Mutex<Window>,
}

impl Default for RefusalLog {
    fn default() -> Self {
        Self {
            sink: Mutex::new(background_sink(std::io::stderr())),
            window: Mutex::default(),
        }
    }
}

impl RefusalLog {
    pub(crate) fn set_sink(&self, sink: RefusalSink) {
        *self
            .sink
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = sink;
    }

    pub(crate) fn record(&self, method: &'static str, reason: RefusalReason, pane: Option<PaneId>) {
        self.record_at(method, reason, pane, Instant::now());
    }

    fn record_at(
        &self,
        method: &'static str,
        reason: RefusalReason,
        pane: Option<PaneId>,
        now: Instant,
    ) {
        let left_out = {
            let mut window = self
                .window
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if window
                .started
                .is_none_or(|started| now.duration_since(started) >= WINDOW)
            {
                window.started = Some(now);
                window.written = 0;
            }
            if window.written >= MAX_RECORDS {
                window.left_out += 1;
                return;
            }
            window.written += 1;
            std::mem::take(&mut window.left_out)
        };
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        let mut line = format!(
            "benterm: {} refused {method}: {}",
            utc_time(seconds),
            reason.text()
        );
        if let Some(pane) = pane {
            line.push_str(&format!(" (pane {pane})"));
        }
        if left_out > 0 {
            line.push_str(&format!(
                "; {left_out} more refusals were not recorded before this one"
            ));
        }
        let sink = self
            .sink
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        sink(&line);
    }
}

/// How many lines wait for the writer at most; the ones over are
/// dropped.
const WAITING_LINES: usize = 64;

/// A sink that writes each line to `out` on a thread of its own, started
/// with the first line. A caller, on the UI thread or a connection's,
/// only hands the line over: it never waits for a full pipe, and a line
/// that finds [`WAITING_LINES`] waiting is dropped. A write that fails,
/// as one to standard error does once the terminal that started the app
/// has closed, is let go: the log is no reason to stop the app.
pub(crate) fn background_sink(out: impl Write + Send + 'static) -> RefusalSink {
    let out = Mutex::new(Some(out));
    let lines: OnceLock<Option<SyncSender<String>>> = OnceLock::new();
    Arc::new(move |line: &str| {
        let sender = lines.get_or_init(|| {
            let mut out = out
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take()?;
            let (sender, waiting) = mpsc::sync_channel::<String>(WAITING_LINES);
            std::thread::Builder::new()
                .name("benterm-refusals".into())
                .spawn(move || {
                    for line in waiting {
                        let _ = writeln!(out, "{line}");
                    }
                })
                .ok()?;
            Some(sender)
        });
        if let Some(sender) = sender {
            let _ = sender.try_send(line.to_owned());
        }
    })
}

/// `seconds` since the Unix epoch as a UTC time.
fn utc_time(seconds: u64) -> String {
    let (days, time) = (seconds / 86_400, seconds % 86_400);
    // The civil date of a count of days, after Howard Hinnant's
    // `civil_from_days`, for days from 1970 on.
    let days = days + 719_468;
    let era = days / 146_097;
    let of_era = days % 146_097;
    let year_of_era = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let day_of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        time / 3_600,
        time % 3_600 / 60,
        time % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture(log: &RefusalLog) -> Arc<Mutex<Vec<String>>> {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = lines.clone();
        log.set_sink(Arc::new(move |line: &str| {
            sink.lock().unwrap().push(line.to_owned());
        }));
        lines
    }

    #[test]
    fn a_record_has_the_time_the_method_the_reason_and_the_pane() {
        let log = RefusalLog::default();
        let lines = capture(&log);
        log.record(
            "pane.list",
            RefusalReason::NeedsControl,
            Some(PaneId::new(4)),
        );
        log.record("pane.list", RefusalReason::NoCredential, None);
        let lines = lines.lock().unwrap();
        assert_eq!(lines.len(), 2);
        let (time, rest) = lines[0]
            .strip_prefix("benterm: ")
            .and_then(|line| line.split_once(' '))
            .unwrap();
        // 2026-12-10T12:34:56Z
        assert_eq!(time.len(), 20, "{time}");
        assert!(time.ends_with('Z') && time.as_bytes()[10] == b'T', "{time}");
        assert_eq!(
            rest,
            "refused pane.list: a pane credential for a method that needs control (pane 4)"
        );
        assert!(
            lines[1].ends_with("refused pane.list: no credential"),
            "{}",
            lines[1]
        );
    }

    #[test]
    fn a_flood_is_cut_to_the_most_a_minute_and_counted_after() {
        let log = RefusalLog::default();
        let lines = capture(&log);
        let start = Instant::now();
        for _ in 0..100 {
            log.record_at("pane.read", RefusalReason::NoCredential, None, start);
        }
        assert_eq!(lines.lock().unwrap().len(), MAX_RECORDS as usize);

        // A minute later the next one is written, with the count of those
        // left out.
        let later = start + WINDOW;
        log.record_at("pane.read", RefusalReason::NoCredential, None, later);
        let lines = lines.lock().unwrap();
        assert_eq!(lines.len(), MAX_RECORDS as usize + 1);
        assert!(
            lines
                .last()
                .unwrap()
                .ends_with("no credential; 90 more refusals were not recorded before this one"),
            "{}",
            lines.last().unwrap()
        );
    }

    #[test]
    fn every_reason_has_its_own_text() {
        use RefusalReason::*;
        let all = [
            NoCredential,
            UnknownCredential,
            ClosedPane,
            ProcessNotTold,
            NotThePanesProcess,
            ProcessUnknown,
            NotBoundToPane,
            NeedsControl,
            ForAnotherPane,
            OutsideItsPeers,
            PeerNotAllowed,
        ];
        let texts: std::collections::HashSet<_> = all.iter().map(|reason| reason.text()).collect();
        assert_eq!(texts.len(), all.len());
        assert!(texts.iter().all(|text| !text.is_empty()));
    }

    /// Fails every write, as standard error does once the terminal that
    /// started the app has closed, and counts the tries.
    struct Failing(Arc<std::sync::atomic::AtomicUsize>);

    impl Write for Failing {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(std::io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
    }

    #[test]
    fn a_failing_output_neither_panics_nor_stops_the_writing() {
        let tries = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let sink = background_sink(Failing(tries.clone()));
        for _ in 0..3 {
            sink("benterm: refused pane.list: no credential");
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while tries.load(std::sync::atomic::Ordering::SeqCst) < 3 {
            assert!(Instant::now() < deadline, "the writing stopped");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Takes its first line only after a while, as a full pipe that
    /// nobody reads.
    struct Stuck(Option<std::sync::mpsc::Receiver<()>>);

    impl Write for Stuck {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if let Some(let_go) = self.0.take() {
                let _ = let_go.recv_timeout(Duration::from_secs(2));
            }
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_stuck_output_does_not_hold_the_caller() {
        let (_let_go, stuck) = std::sync::mpsc::channel();
        let sink = background_sink(Stuck(Some(stuck)));
        let started = Instant::now();
        for _ in 0..1000 {
            sink("benterm: refused pane.list: no credential");
        }
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn the_time_is_told_in_utc() {
        assert_eq!(utc_time(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_time(1_796_900_096), "2026-12-10T10:54:56Z");
        assert_eq!(utc_time(951_782_400), "2000-02-29T00:00:00Z");
    }
}
