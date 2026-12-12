//! What the programs of one terminal told of themselves with OSC 7501:
//! a record for each id, and one for the program itself.

use std::collections::HashMap;

pub use benterm_core::ProgramRecord;
use benterm_core::{ProgramState, ProgramStatus};

/// The most records one terminal keeps. A program cannot make the
/// terminal keep more, however many ids it reports under.
const RECORD_LIMIT: usize = 256;

/// What a part of a program told last, as the terminal hands it out:
/// what a line under the program's row is made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramPartRecord {
    pub id: String,
    pub title: Option<String>,
    pub progress: Option<u8>,
    /// The serial of the part's last report; see [`ProgramRecord`].
    pub serial: u64,
}

/// The records of the parts of a program, in no order, as they were
/// after `changes` changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramParts {
    /// How many times the parts changed: a part told, or parts dropped.
    pub changes: u64,
    pub parts: Vec<ProgramPartRecord>,
}

#[derive(Default)]
pub(crate) struct ProgramRecords {
    /// By id; the id of the program itself is the empty one.
    records: HashMap<String, ProgramRecord>,
    serial: u64,
    /// How many times the program itself began to work: told that it
    /// is working when its record did not say so.
    work: u64,
    /// How many times the records under an id changed.
    parts_changes: u64,
}

impl ProgramRecords {
    /// Takes a report: it replaces all its record held. Past the limit,
    /// the record that was told least recently makes room.
    pub(crate) fn report(&mut self, status: ProgramStatus) {
        self.serial += 1;
        let id = status.id.clone().unwrap_or_default();
        let parts_before = self.parts_len();
        if self.records.len() >= RECORD_LIMIT && !self.records.contains_key(&id) {
            let oldest = self
                .records
                .iter()
                .min_by_key(|(_, record)| record.serial)
                .map(|(id, _)| id.clone());
            if let Some(oldest) = oldest {
                self.records.remove(&oldest);
            }
        }
        // Working told again while it works, as an agent does whose
        // turn is over while a command it left behind runs, is the same
        // work.
        let working = |record: &ProgramRecord| record.status.state == ProgramState::Working;
        if id.is_empty()
            && status.state == ProgramState::Working
            && !self.root().is_some_and(working)
        {
            self.work += 1;
        }
        let record = ProgramRecord {
            status,
            serial: self.serial,
            work: self.work,
        };
        // A part told, or one that made room for the program itself.
        if !id.is_empty() || self.parts_len() != parts_before {
            self.parts_changes += 1;
        }
        self.records.insert(id, record);
    }

    /// How many records are under an id.
    fn parts_len(&self) -> usize {
        self.records.len() - usize::from(self.records.contains_key(""))
    }

    /// Counts a change of the parts if any went since `before` of them
    /// were held.
    fn note_dropped_parts(&mut self, before: usize) {
        if self.parts_len() != before {
            self.parts_changes += 1;
        }
    }

    /// Removes the record `id` and every record beneath it, or every
    /// record for `None`.
    pub(crate) fn clear(&mut self, id: Option<&str>) {
        let before = self.parts_len();
        match id {
            None => self.records.clear(),
            Some(id) => self.records.retain(|key, _| {
                let beneath = key
                    .strip_prefix(id)
                    .is_some_and(|rest| rest.starts_with('/'));
                key != id && !beneath
            }),
        }
        self.note_dropped_parts(before);
    }

    /// The program ended or a prompt started: what was going on is over,
    /// and what was reached stays to be found.
    pub(crate) fn end_run(&mut self) {
        let before = self.parts_len();
        self.records.retain(|_, record| {
            !matches!(
                record.status.state,
                ProgramState::Working | ProgramState::Blocked
            )
        });
        self.note_dropped_parts(before);
    }

    /// What the program itself told last.
    pub(crate) fn root(&self) -> Option<&ProgramRecord> {
        self.records.get("")
    }

    /// What the parts of the program told last, every record under an
    /// id, unless they are as they were after `seen` changes. Only what
    /// a line under the program's row needs is copied.
    pub(crate) fn parts_since(&self, seen: u64) -> Option<ProgramParts> {
        if seen == self.parts_changes {
            return None;
        }
        let parts = self
            .records
            .iter()
            .filter(|(id, _)| !id.is_empty())
            .map(|(id, record)| ProgramPartRecord {
                id: id.clone(),
                title: record.status.title.clone(),
                progress: record.status.progress,
                serial: record.serial,
            })
            .collect();
        Some(ProgramParts {
            changes: self.parts_changes,
            parts,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(state: ProgramState, id: Option<&str>) -> ProgramStatus {
        ProgramStatus {
            state,
            id: id.map(str::to_owned),
            kind: None,
            progress: None,
            app: None,
            title: None,
            msg: None,
        }
    }

    fn ids(records: &ProgramRecords) -> Vec<&str> {
        let mut ids: Vec<&str> = records.records.keys().map(String::as_str).collect();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn clear_removes_a_record_and_those_beneath_it_only() {
        let mut records = ProgramRecords::default();
        for id in [None, Some("build"), Some("build/test"), Some("builder")] {
            records.report(status(ProgramState::Working, id));
        }
        records.clear(Some("build"));
        assert_eq!(ids(&records), ["", "builder"]);
        records.clear(Some("missing"));
        assert_eq!(ids(&records), ["", "builder"]);
        records.clear(None);
        assert!(ids(&records).is_empty());
    }

    #[test]
    fn a_report_replaces_all_its_record_held() {
        let mut records = ProgramRecords::default();
        records.report(ProgramStatus {
            app: Some("cargo".into()),
            ..status(ProgramState::Working, None)
        });
        records.report(status(ProgramState::Done, None));
        let root = records.root().unwrap();
        assert_eq!(root.status, status(ProgramState::Done, None));
        assert_eq!(root.serial, 2);
    }

    #[test]
    fn a_record_tells_how_many_times_the_program_itself_began_to_work() {
        let mut records = ProgramRecords::default();
        records.report(status(ProgramState::Working, None));
        records.report(status(ProgramState::Working, Some("part")));
        records.report(status(ProgramState::Done, None));
        assert_eq!(records.root().unwrap().work, 1);
        records.clear(None);
        records.report(status(ProgramState::Working, None));
        records.report(status(ProgramState::Blocked, None));
        assert_eq!(records.root().unwrap().work, 2);
    }

    /// Claude Code tells `working` again and again while a command it
    /// left running behind is not over.
    #[test]
    fn working_told_again_while_working_is_no_new_work() {
        let mut records = ProgramRecords::default();
        records.report(status(ProgramState::Working, None));
        records.report(status(ProgramState::Working, Some("part")));
        records.report(status(ProgramState::Working, None));
        records.clear(Some("part"));
        records.report(status(ProgramState::Working, None));
        let root = records.root().unwrap();
        assert_eq!((root.serial, root.work), (4, 1));
        // After anything else it told, and after its record went.
        records.report(status(ProgramState::Blocked, None));
        records.report(status(ProgramState::Working, None));
        assert_eq!(records.root().unwrap().work, 2);
        records.end_run();
        records.report(status(ProgramState::Working, None));
        assert_eq!(records.root().unwrap().work, 3);
        records.clear(None);
        records.report(status(ProgramState::Working, None));
        assert_eq!(records.root().unwrap().work, 4);
    }

    #[test]
    fn past_the_limit_the_record_told_least_recently_makes_room() {
        let mut records = ProgramRecords::default();
        records.report(status(ProgramState::Working, Some("first")));
        records.report(status(ProgramState::Idle, None));
        for n in 2..RECORD_LIMIT {
            records.report(status(ProgramState::Working, Some(&format!("n{n}"))));
        }
        // Told again, "first" is no longer the oldest.
        records.report(status(ProgramState::Working, Some("first")));
        assert_eq!(records.records.len(), RECORD_LIMIT);
        records.report(status(ProgramState::Working, Some("one-more")));
        assert_eq!(records.records.len(), RECORD_LIMIT);
        assert!(records.root().is_none());
        assert!(records.records.contains_key("first"));
        assert!(records.records.contains_key("one-more"));
    }

    fn part_ids(parts: &ProgramParts) -> Vec<&str> {
        let mut ids: Vec<&str> = parts.parts.iter().map(|part| part.id.as_str()).collect();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn the_parts_are_the_records_under_an_id() {
        let mut records = ProgramRecords::default();
        for id in [Some("test"), None, Some("build/link"), Some("build")] {
            records.report(status(ProgramState::Working, id));
        }
        let parts = records.parts_since(u64::MAX).unwrap();
        assert_eq!(part_ids(&parts), ["build", "build/link", "test"]);
    }

    /// The UI asks for the parts at every wake, which ordinary output
    /// brings: they are copied only when they changed.
    #[test]
    fn the_parts_are_handed_out_only_after_they_changed() {
        let mut records = ProgramRecords::default();
        records.report(status(ProgramState::Working, None));
        records.report(status(ProgramState::Done, Some("build")));
        let seen = records.parts_since(0).unwrap().changes;
        assert_eq!(records.parts_since(seen), None);
        // What the program itself tells is no change of its parts.
        records.report(status(ProgramState::Working, None));
        assert_eq!(records.parts_since(seen), None);
        // Nor is an end of a run that drops none of them.
        records.end_run();
        records.clear(Some("missing"));
        assert_eq!(records.parts_since(seen), None);

        records.report(status(ProgramState::Working, Some("test")));
        let seen = records.parts_since(seen).unwrap().changes;
        records.end_run();
        let parts = records.parts_since(seen).unwrap();
        assert_eq!(part_ids(&parts), ["build"]);
        records.clear(Some("build"));
        let parts = records.parts_since(parts.changes).unwrap();
        assert!(parts.parts.is_empty());
    }

    #[test]
    fn the_end_of_a_run_drops_every_working_and_blocked_record() {
        let mut records = ProgramRecords::default();
        records.report(status(ProgramState::Done, None));
        records.report(status(ProgramState::Blocked, Some("a")));
        records.report(status(ProgramState::Working, Some("b")));
        records.report(status(ProgramState::Error, Some("c")));
        records.end_run();
        assert_eq!(ids(&records), ["", "c"]);
    }
}
