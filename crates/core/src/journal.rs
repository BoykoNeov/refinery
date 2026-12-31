//! What has happened to the plant, as one list (M102, docs/DESIGN.md §102):
//! every alarm that has stood, with when it cleared, and every command the
//! engine took.
//!
//! `Snapshot::alarms` is what is wrong now; an alarm that clears is gone from
//! it, and it does not say what a person did. This keeps both. It is history,
//! not state: no snapshot carries it and no tick reads it, so it is read
//! through `Engine::journal`, not published each tick.

use crate::alarms::{Alarm, AlarmKind, AlarmPoint, Severity};
use crate::snapshot::Command;
use serde::{Deserialize, Serialize};

/// One thing that happened.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    /// An alarm's `Alarm::since_tick`; the tick the plant stood at when a
    /// command was sent.
    pub since_tick: u64,
    /// The tick of the first look that no longer found the alarm. Absent on one
    /// still standing, and on a command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_tick: Option<u64>,
    #[serde(flatten)]
    pub what: Happened,
}

/// `"alarm": {…}` or `"command": {…}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Happened {
    Alarm {
        at: AlarmPoint,
        kind: AlarmKind,
        severity: Severity,
    },
    /// A command the engine accepted, as sent. One it refused did nothing to
    /// the plant and is not here.
    Command(Command),
}

/// Write down what changed between two looks, `before` and `now`, the second
/// taken at `tick`: the end of each alarm gone, then each new one.
pub(crate) fn follow(journal: &mut Vec<Entry>, before: &[Alarm], now: &[Alarm], tick: u64) {
    let stands = |list: &[Alarm], alarm: &Alarm| {
        list.iter()
            .any(|other| other.at == alarm.at && other.kind == alarm.kind)
    };
    for gone in before.iter().filter(|alarm| !stands(now, alarm)) {
        let open = journal.iter_mut().rev().find(|entry| {
            entry.until_tick.is_none()
                && matches!(entry.what, Happened::Alarm { at, kind, .. }
                    if at == gone.at && kind == gone.kind)
        });
        if let Some(entry) = open {
            entry.until_tick = Some(tick);
        }
    }
    for new in now.iter().filter(|alarm| !stands(before, alarm)) {
        journal.push(Entry {
            since_tick: new.since_tick,
            until_tick: None,
            what: Happened::Alarm {
                at: new.at,
                kind: new.kind,
                severity: new.severity,
            },
        });
    }
}
