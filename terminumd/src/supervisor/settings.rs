// SPDX-License-Identifier: AGPL-3.0-only OR LicenseRef-Commercial
//! AC-220: the project pack contains preferences. Command authority lives separately.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};

use crate::tasks::ops::sql;
use super::{Detector, Mode, Rule, Threshold, outside_feedback::ReferenceBase, outside_indicators, probes, scoreboard::Key};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Level {
    Observer,
    Advisor,
    #[default]
    Operator,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Tiers {
    small: Option<String>,
    medium: Option<String>,
    strong: Option<String>,
}

impl Tiers {
    pub(super) fn investigation(&self, level: u8) -> (&'static str, Option<&str>) {
        match level {
            3 => ("strong", self.strong.as_deref()),
            2 => ("medium", self.medium.as_deref()),
            _ => ("small", self.small.as_deref()),
        }
    }

    pub(super) fn choices(&self) -> [Option<&str>; 3] {
        [self.small.as_deref(), self.medium.as_deref(), self.strong.as_deref()]
    }

    pub fn is_empty(&self) -> bool {
        self.choices().into_iter().all(|id| id.is_none())
    }

    // A deleted agent never grants round authority to a replacement with the same name.
    fn retain_project(&mut self, tx: &Transaction, project: &str, reject: bool) -> Result<(), String> {
        let mut has = tx.prepare_cached("SELECT EXISTS(SELECT 1 FROM agents WHERE id = ?1 AND project = ?2)").map_err(sql)?;
        for (tier, slot) in [("Small", &mut self.small), ("Medium", &mut self.medium), ("Strong", &mut self.strong)] {
            if let Some(id) = slot.as_deref()
                && !has.query_row((id, project), |r| r.get::<_, bool>(0)).map_err(sql)?
            {
                if reject {
                    return Err(format!("{tier}: choose a tier agent from this project's pool."));
                }
                *slot = None;
            }
        }
        Ok(())
    }
}

/// An owner-pressed round's time limit in minutes (AC-237): the one limit a round has.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct RoundMinutes(pub u32);

impl Default for RoundMinutes {
    fn default() -> Self { Self(30) }
}

impl RoundMinutes {
    pub(super) fn seconds(self) -> i64 { i64::from(self.0) * 60 }
}

/// Drops the fields of removed settings from a stored or imported pack, so an older pack still reads.
/// `value` deserialized once the removed settings are dropped from it, or from its field `part`.
pub(super) fn from_value<T: serde::de::DeserializeOwned>(mut value: serde_json::Value, part: Option<&str>) -> serde_json::Result<T> {
    if let Some(pack) = match part { Some(part) => value.get_mut(part), None => Some(&mut value) } {
        drop_removed(pack);
    }
    serde_json::from_value(value)
}

fn drop_removed(pack: &mut serde_json::Value) {
    let Some(pack) = pack.as_object_mut() else { return };
    pack.remove("budgets");
    for (part, field) in [("tiers", "independent"), ("guardrails", "decisions_minimum"), ("guardrails", "decisions_standard_errors")] {
        if let Some(part) = pack.get_mut(part).and_then(serde_json::Value::as_object_mut) { part.remove(field); }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Charter {
    pub(super) mission: String,
    users: Vec<String>,
    risk_appetite: String,
    never: Vec<String>,
    /// A checkable detector's ID to the never line its firing breaks (AC-213).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    never_checks: BTreeMap<String, String>,
    priorities: Vec<String>,
    pub(super) priority_review_at: Option<i64>,
    pub allocation: BTreeMap<String, f64>,
    pub(super) allocation_review_at: Option<i64>,
    indicators: Indicators,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) indicator_targets: BTreeMap<Key, String>,
    pub(super) outside_indicators: BTreeMap<String, outside_indicators::Setting>,
    pub(super) surfaces: super::surfaces::Surfaces,
    /// A project's manager wrote it (AC-284) and the owner has not saved since: the tab marks it for review.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) drafted_by_manager: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Indicators {
    involvement: bool,
    stability: bool,
    lead_time: bool,
    releases: bool,
    backlog: bool,
    cognitive_load: bool,
    operations: bool,
}

impl Default for Indicators {
    fn default() -> Self {
        Self { involvement: true, stability: true, lead_time: true, releases: true,
            backlog: true, cognitive_load: true, operations: true }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Probes {
    git: bool,
    git_file_line_cap: Option<u32>,
    gate_record: bool,
    code_host: bool,
    feedback: BTreeMap<String, ReferenceBase>,
}

impl Default for Probes {
    fn default() -> Self {
        Self { git: true, git_file_line_cap: None, gate_record: true, code_host: true, feedback: BTreeMap::new() }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Guardrails {
    threshold_percent: f64,
}

impl Default for Guardrails {
    fn default() -> Self {
        Self { threshold_percent: 50. }
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct RuleSettings {
    pub(super) mode: Option<Mode>,
    pub(super) window_days: Option<u16>,
    pub(super) threshold: Option<Threshold>,
    pub(super) mute: Option<Mute>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) owner_live: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Mute {
    pub(super) reason: String,
    pub(super) until: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) mode: Option<Mode>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Settings {
    pub(super) level: Level,
    pub tiers: Tiers,
    pub round_minutes: RoundMinutes,
    pub charter: Charter,
    pub detectors: BTreeMap<String, RuleSettings>,
    probes: Probes,
    guardrails: Guardrails,
    language: Option<String>,
    pub(super) engine_board: Option<String>,
    p0_waiting: super::waiting::Hours,
}

impl Settings {
    pub(super) fn gate_enabled(&self) -> bool { self.probes.gate_record }

    pub(super) fn threshold_band(&self) -> f64 {
        self.guardrails.threshold_percent / 100.0
    }

    pub(super) fn owner_live(&self, rule: Rule) -> bool {
        self.detectors.get(rule.id()).is_some_and(|config| config.owner_live)
    }

    pub(super) fn delivery(&self, rule: Rule, at: i64) -> Option<Mode> {
        self.detectors.get(rule.id()).and_then(|change| change.mute.as_ref())
            .filter(|mute| at < mute.until).map(|mute| mute.mode.unwrap_or(Mode::Off))
    }

    pub(super) fn investigation_charter(&self) -> [&[String]; 2] {
        [&self.charter.never, &self.charter.priorities]
    }

    /// The never line the owner tied to `rule`'s checked fact (AC-213).
    pub(super) fn never_tied(&self, rule: Rule) -> Option<&String> {
        self.charter.never_checks.get(rule.id())
    }

    pub(super) fn indicator_enabled(&self, key: Key) -> bool {
        let i = &self.charter.indicators;
        match key {
            Key::Involvement => i.involvement,
            Key::Stability => i.stability,
            Key::LeadTime => i.lead_time,
            Key::Releases => i.releases,
            Key::Backlog => i.backlog,
            Key::CognitiveLoad => i.cognitive_load,
            Key::Operations => i.operations,
        }
    }

    pub fn mode(&self, rule: Rule) -> Mode {
        let default = match rule {
            Rule::PriorityChurn | Rule::RubberStamp | Rule::StalePlan | Rule::Subagents
                if self.never_tied(rule).is_none() => Mode::Off,
            _ => Mode::Live,
        };
        self.detectors.get(rule.id()).and_then(|change| change.mode).unwrap_or(default)
    }

    pub fn detector(&self, rule: Rule) -> Detector {
        let mut detector = Detector::for_rule(rule);
        let change = self.detectors.get(rule.id());
        detector.mode = self.mode(rule);
        if let Some(days) = change.and_then(|s| s.window_days) {
            detector.window_days = days;
        }
        if let Some(threshold) = change.and_then(|s| s.threshold) {
            detector.threshold = threshold;
        }
        if rule == Rule::Allocation {
            detector.allocation = self.charter.allocation.clone();
        }
        detector.never = self.never_tied(rule).cloned();
        if matches!(rule, Rule::Starved | Rule::UserBugAge) {
            detector.p0_hours = self.p0_waiting;
        }
        detector
    }

    pub fn muted(&self, rule: Rule, at: i64) -> bool {
        self.delivery(rule, at).is_some()
    }

    fn validate(&self) -> Result<(), String> {
        if self.charter.indicator_targets.values().any(|goal| {
            goal.trim().is_empty() || goal.len() > 240 || goal.chars().any(char::is_control)
        }) {
            return Err("Use nonblank indicator targets of up to 240 bytes each.".into());
        }
        if self.probes.git_file_line_cap == Some(0) { return Err("The Git source file line limit must be positive.".into()); }
        outside_indicators::validate(&self.charter.outside_indicators)?;
        super::breach::validate(&self.charter.never, &self.charter.never_checks)?;
        if self.probes.feedback.len() > 32 || self.probes.feedback.iter().any(|(probe, base)| {
            !probes::probe_id(probe) || !base.valid()
        }) {
            return Err("Use up to 32 feedback probes, each with a probe ID and an HTTPS reference base ending in a slash.".into());
        }
        self.charter.surfaces.validate()?;
        self.p0_waiting.validate()?;
        if !(5..=240).contains(&self.round_minutes.0) {
            return Err("Give a round time limit of 5 to 240 minutes.".into());
        }
        if !(0.0..=100.0).contains(&self.guardrails.threshold_percent) {
            return Err("Invalid Supervisor guardrail.".into());
        }
        if !self.detector(Rule::Allocation).valid() {
            return Err("Allocation shares must use known task types and add up to 1.".into());
        }
        for (name, change) in &self.detectors {
            let rule = Rule::named(name)?;
            if !rule.configurable() {
                return Err("The collector heartbeat watchdog uses a fixed threshold.".into());
            }
            if rule.id() != name || !self.detector(rule).valid() {
                return Err(format!("{name}: invalid Supervisor detector settings."));
            }
            if change.mute.as_ref().is_some_and(|m| m.reason.trim().is_empty() || m.until <= 0 || m.mode == Some(Mode::Live)) {
                return Err(format!("{name}: a detector mute needs a reason and an end time."));
            }
        }
        Ok(())
    }
}

#[derive(Serialize)]
pub(super) struct Saved {
    pub revision: i64,
    pub settings: Settings,
}

/// Read only the live authorization level. A missing field in an older pack uses the default.
pub(crate) fn level(tx: &Transaction, project: &str) -> Result<Level, String> {
    let value: Option<String> = tx.query_row("SELECT pack -> 'level' FROM supervisor_settings WHERE project = ?1",
        [project], |r| r.get(0)).optional().map_err(sql)?.flatten();
    value.map(|json| serde_json::from_str(&json).map_err(|_| "Invalid saved Supervisor level.".into()))
        .transpose().map(Option::unwrap_or_default)
}

pub(super) fn revision(tx: &Transaction, project: &str) -> Result<i64, String> {
    tx.query_row("SELECT revision FROM supervisor_settings WHERE project = ?1", [project], |row| row.get(0))
        .optional().map(|revision| revision.unwrap_or_default()).map_err(sql)
}

pub(super) fn recall_due(tx: &Transaction, project: &str, previous: i64, at: i64) -> Result<(i64, bool), String> {
    tx.query_row("SELECT revision, EXISTS (SELECT 1 FROM json_each(pack, '$.detectors') AS detector
        WHERE json_extract(detector.value, '$.mute.until') > ?2 AND json_extract(detector.value, '$.mute.until') <= ?3)
        FROM supervisor_settings WHERE project = ?1", (project, previous, at),
        |r| Ok((r.get(0)?, r.get(1)?))).optional().map(|row| row.unwrap_or_default()).map_err(sql)
}

pub(super) fn read(tx: &Transaction, project: &str) -> Result<Saved, String> {
    let saved: Option<(i64, String)> = tx.query_row(
        "SELECT revision, pack FROM supervisor_settings WHERE project = ?1",
        [project], |r| Ok((r.get(0)?, r.get(1)?)),
    ).optional().map_err(sql)?;
    let Some((revision, json)) = saved else {
        return Ok(Saved { revision: 0, settings: Settings::default() });
    };
    // schema69 stripped removed fields from stored packs; an older terminumd can write them again.
    let mut settings: Settings = serde_json::from_str(&json).and_then(|pack| from_value(pack, None))
        .map_err(|_| "Invalid saved Supervisor settings.")?;
    settings.tiers.retain_project(tx, project, false)?;
    if settings.engine_board.as_deref().is_some_and(|id| crate::tasks::ops::check_project(tx, id).is_err()) {
        settings.engine_board = None;
    }
    Ok(Saved { revision, settings })
}

/// The most a project's saved settings hold, in bytes.
pub(crate) const MOST: usize = 64 * 1024;

/// Imports preserve the destination's agent choices and its switch. A copied pack can't select a pool.
pub(super) fn write(
    tx: &Transaction, project: &str, revision: i64, mut settings: Settings, imported: bool,
) -> Result<Saved, String> {
    settings.charter.drafted_by_manager = false;
    let source = if imported { SaveSource::Import } else { SaveSource::Owner };
    save(tx, project, revision, settings, source, crate::tasks::ops::now())
}

/// A manager's charter draft (AC-284): saved as the owner's save would, marked until the owner saves.
pub(super) fn write_draft(tx: &Transaction, project: &str, revision: i64, mut settings: Settings) -> Result<Saved, String> {
    settings.charter.drafted_by_manager = true;
    save(tx, project, revision, settings, SaveSource::Owner, crate::tasks::ops::now())
}

pub(super) fn write_at(
    tx: &Transaction, project: &str, revision: i64, settings: Settings, at: i64,
) -> Result<Saved, String> {
    save(tx, project, revision, settings, SaveSource::ConfigChange, at)
}

#[derive(Clone, Copy, PartialEq)]
enum SaveSource { Owner, Import, ConfigChange }

fn save(
    tx: &Transaction, project: &str, revision: i64, mut settings: Settings, source: SaveSource, at: i64,
) -> Result<Saved, String> {
    let previous = read(tx, project)?;
    if revision != previous.revision {
        return Err("Supervisor settings changed. Reload them and try again.".into());
    }
    let imported = source == SaveSource::Import;
    if imported {
        settings.tiers = previous.settings.tiers.clone();
        settings.level = previous.settings.level;
        settings.engine_board = previous.settings.engine_board.clone();
    } else {
        settings.tiers.retain_project(tx, project, true)?;
    }
    let attached = tx.query_row("SELECT EXISTS(SELECT 1 FROM project_supervisor
        WHERE project = ?1 AND (attachment IS NOT NULL OR enabled = 1))", [project], |r| r.get::<_, bool>(0)).map_err(sql)?;
    if source != SaveSource::ConfigChange {
        for (name, rule) in &mut settings.detectors {
            let prior = previous.settings.detectors.get(name);
            rule.owner_live = !imported && prior.is_some_and(|prior| prior.owner_live);
            if let Some(mute) = &mut rule.mute {
                let former = prior.and_then(|p| p.mute.as_ref());
                if imported || former != Some(mute) {
                    mute.owner = Some(crate::tasks::store::HUMAN.into());
                }
            }
        }
    }
    if let Some(engine) = &settings.engine_board {
        crate::tasks::ops::check_project(tx, engine)?;
    }
    settings.validate()?;
    let mut suspended = Vec::new();
    for &rule in Rule::ALL {
        let old = previous.settings.mode(rule);
        let mut new = settings.mode(rule);
        if attached && source != SaveSource::ConfigChange && new != Mode::Off
            && (old == Mode::Off || (imported && old == Mode::Shadow))
        {
            new = Mode::Shadow;
            let config = settings.detectors.entry(rule.id().into()).or_default();
            config.mode = Some(new);
            config.owner_live = false;
        }
        if old != new {
            if attached && source != SaveSource::ConfigChange && matches!((old, new), (Mode::Off, _) | (_, Mode::Off)) {
                suspended.push(rule);
            }
            if source == SaveSource::ConfigChange && matches!((old, new), (Mode::Off, _) | (_, Mode::Off)) {
                if new != Mode::Live { super::config_lifecycle::quiet_signals(tx, project, rule)?; }
            } else {
                super::config_lifecycle::mode_changed(tx, project, rule, new, at)?;
            }
        }
    }
    super::attach::retire_live(tx, project, &suspended)?;
    let revision = revision + 1;
    let pack = serde_json::to_string(&settings).map_err(|_| "Could not encode Supervisor settings.")?;
    if pack.len() > MOST {
        return Err("Supervisor preferences must fit in 64 KiB.".into());
    }
    tx.execute("INSERT INTO supervisor_settings (project, revision, pack) VALUES (?1, ?2, ?3)
        ON CONFLICT (project) DO UPDATE SET revision = excluded.revision, pack = excluded.pack",
        (project, revision, pack)).map_err(sql)?;
    Ok(Saved { revision, settings })
}
