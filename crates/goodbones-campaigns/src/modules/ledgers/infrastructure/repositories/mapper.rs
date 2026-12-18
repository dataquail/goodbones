//! The aggregates as JSON values: the keys in the order their schemas name them, which is the
//! order Effect's decode rebuilds a value in, and so the order either engine writes.

use goodbones_core::kernel::value::Value;
use goodbones_core::modules::manifest::domain::schema::{Field, Schema, check, optional, required};

use crate::kernel::record::Record;
use crate::kernel::value::{field, number_of, object, string, string_list, strings, text_of};
use crate::modules::ledgers::domain::ledger::root::{Change, Concession, Ledger, SectorLedger};
use crate::modules::ledgers::domain::measure_ledger::root::{
    MeasureConcession, MeasureLedger, MeasureSectorLedger,
};
use crate::modules::ledgers::domain::plan::root::{PlanPhase, PlanRecord, PlanVersion};
use crate::modules::ledgers::domain::ports::repositories::ObjectiveLedger;
use crate::modules::ledgers::domain::sector_record::root::{
    Attestation, Note, Revocation, SectorRecord,
};
use crate::modules::sectors::domain::sectors::IMPLICIT_SECTOR;

/// How the oracle words a file that parses and is not what it should be: it prints the decode's
/// issue with `String(…)`, which for an Effect 4 issue is this and nothing more.
const UNDECODABLE: &str = "[object Object]";

fn strict(fields: Vec<Field>) -> Schema {
    Schema::Struct(fields)
}

fn texts(names: &[&'static str]) -> Vec<Field> {
    names
        .iter()
        .map(|name| required(name, Schema::String))
        .collect()
}

fn numbers(names: &[&'static str]) -> Vec<Field> {
    names
        .iter()
        .map(|name| required(name, Schema::Finite))
        .collect()
}

fn list_of(schema: Schema) -> Schema {
    Schema::Array(Box::new(schema))
}

fn fits(schema: &Schema, value: &Value) -> Result<(), String> {
    let mut issues = Vec::new();
    check(schema, value, &[], &mut issues);
    if issues.is_empty() {
        Ok(())
    } else {
        Err(UNDECODABLE.to_owned())
    }
}

/// `Schema.Literal(n)` on a `version` whose shape [`fits`] has checked.
fn version_in(value: &Value, known: &[f64]) -> Result<f64, String> {
    number_of(value, "version")
        .filter(|version| known.contains(version))
        .ok_or_else(|| UNDECODABLE.to_owned())
}

fn text(value: &Value, key: &str) -> String {
    text_of(value, key).unwrap_or_default().to_owned()
}

fn number(value: &Value, key: &str) -> f64 {
    number_of(value, key).unwrap_or_default()
}

fn items<'v>(value: &'v Value, key: &str) -> &'v [Value] {
    field(value, key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// `Schema.NullOr(…)`: the key is required, and its value may be null.
fn nullable(name: &'static str) -> Field {
    required(name, Schema::Unknown)
}

fn record_of<T>(value: &Value, key: &str, item: impl Fn(&Value) -> T) -> Record<T> {
    field(value, key)
        .and_then(Value::as_object)
        .map(|entries| {
            entries
                .iter()
                .map(|(name, one)| (name.clone(), item(one)))
                .collect()
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------
// The holdout ledger

fn sector_ledger_schema() -> Schema {
    let mut fields = texts(&["entered", "lastCleared"]);
    fields.extend(numbers(&["initial", "cleared", "closed"]));
    fields.push(required("holdouts", list_of(Schema::String)));
    strict(fields)
}

fn growth_schema() -> Schema {
    let mut fields = texts(&["sector", "at", "by", "reason"]);
    fields.extend(numbers(&["delta"]));
    fields.push(required("holdouts", list_of(Schema::String)));
    strict(fields)
}

fn rebaseline_schema() -> Schema {
    let mut fields = texts(&["sector", "at", "by", "reason"]);
    fields.extend(numbers(&["from", "to"]));
    strict(fields)
}

fn ledger_schema() -> Schema {
    let mut fields = texts(&["campaign", "objective", "created"]);
    fields.extend(numbers(&["version"]));
    fields.push(required(
        "sectors",
        Schema::Record(Box::new(sector_ledger_schema())),
    ));
    fields.push(required(
        "concessions",
        list_of(Schema::Union(vec![growth_schema(), rebaseline_schema()])),
    ));
    strict(fields)
}

/// The family's first ledger: one campaign, one detector, one flat list.
fn first_layout_schema() -> Schema {
    let mut regression = texts(&["at", "by", "reason"]);
    regression.extend(numbers(&["delta"]));
    regression.push(required("entries", list_of(Schema::String)));
    let mut fields = texts(&["id", "created", "lastProgress"]);
    fields.extend(numbers(&["version", "initial", "fixed"]));
    fields.push(required("regressions", list_of(strict(regression))));
    fields.push(required("entries", list_of(Schema::String)));
    strict(fields)
}

pub fn is_first_layout(raw: &Value) -> bool {
    number_of(raw, "version") == Some(1.0)
}

pub fn is_measure_ledger(raw: &Value) -> bool {
    text_of(raw, "kind") == Some("measure")
}

fn concession_of(value: &Value) -> Concession {
    Concession {
        sector: text(value, "sector"),
        at: text(value, "at"),
        by: text(value, "by"),
        reason: text(value, "reason"),
        change: match number_of(value, "delta") {
            Some(delta) => Change::Growth {
                delta,
                holdouts: string_list(value, "holdouts").unwrap_or_default(),
            },
            None => Change::Rebaseline {
                from: number(value, "from"),
                to: number(value, "to"),
            },
        },
    }
}

pub fn decode_ledger(raw: &Value) -> Result<Ledger, String> {
    if is_first_layout(raw) {
        return decode_first_layout(raw);
    }
    fits(&ledger_schema(), raw)?;
    version_in(raw, &[2.0])?;
    Ok(Ledger {
        campaign: text(raw, "campaign"),
        objective: text(raw, "objective"),
        created: text(raw, "created"),
        sectors: record_of(raw, "sectors", |one| SectorLedger {
            entered: text(one, "entered"),
            initial: number(one, "initial"),
            cleared: number(one, "cleared"),
            closed: number(one, "closed"),
            last_cleared: text(one, "lastCleared"),
            holdouts: string_list(one, "holdouts").unwrap_or_default(),
        }),
        concessions: items(raw, "concessions")
            .iter()
            .map(concession_of)
            .collect(),
    })
}

/// Read as one sector, the implicit one, and rewritten in the new layout on the next `clear`.
fn decode_first_layout(raw: &Value) -> Result<Ledger, String> {
    fits(&first_layout_schema(), raw)?;
    let mut sectors = Record::new();
    sectors.insert(
        IMPLICIT_SECTOR,
        SectorLedger {
            entered: text(raw, "created"),
            initial: number(raw, "initial"),
            cleared: number(raw, "fixed"),
            closed: 0.0,
            last_cleared: text(raw, "lastProgress"),
            holdouts: string_list(raw, "entries").unwrap_or_default(),
        },
    );
    Ok(Ledger {
        campaign: text(raw, "id"),
        objective: text(raw, "id"),
        created: text(raw, "created"),
        sectors,
        concessions: items(raw, "regressions")
            .iter()
            .map(|one| Concession {
                sector: IMPLICIT_SECTOR.to_owned(),
                at: text(one, "at"),
                by: text(one, "by"),
                reason: text(one, "reason"),
                change: Change::Growth {
                    delta: number(one, "delta"),
                    holdouts: string_list(one, "entries").unwrap_or_default(),
                },
            })
            .collect(),
    })
}

pub fn ledger_value(ledger: &Ledger) -> Value {
    object(vec![
        ("version", Some(Value::Number(2.0))),
        ("campaign", Some(string(&ledger.campaign))),
        ("objective", Some(string(&ledger.objective))),
        ("created", Some(string(&ledger.created))),
        (
            "sectors",
            Some(ledger.sectors.to_value(|one| {
                object(vec![
                    ("entered", Some(string(&one.entered))),
                    ("initial", Some(Value::Number(one.initial))),
                    ("cleared", Some(Value::Number(one.cleared))),
                    ("closed", Some(Value::Number(one.closed))),
                    ("lastCleared", Some(string(&one.last_cleared))),
                    ("holdouts", Some(strings(&one.holdouts))),
                ])
            })),
        ),
        (
            "concessions",
            Some(Value::Array(
                ledger.concessions.iter().map(concession_value).collect(),
            )),
        ),
    ])
}

fn concession_value(one: &Concession) -> Value {
    let mut entries = vec![
        ("sector", Some(string(&one.sector))),
        ("at", Some(string(&one.at))),
        ("by", Some(string(&one.by))),
    ];
    match &one.change {
        Change::Growth { delta, holdouts } => entries.extend([
            ("delta", Some(Value::Number(*delta))),
            ("reason", Some(string(&one.reason))),
            ("holdouts", Some(strings(holdouts))),
        ]),
        Change::Rebaseline { from, to } => entries.extend([
            ("from", Some(Value::Number(*from))),
            ("to", Some(Value::Number(*to))),
            ("reason", Some(string(&one.reason))),
        ]),
    }
    object(entries)
}

// ---------------------------------------------------------------------------------------------
// The scalar ledger

fn measure_ledger_schema() -> Schema {
    let mut sector = texts(&["entered", "lastImproved"]);
    sector.extend(numbers(&["initial", "recorded", "improved"]));
    sector.push(nullable("closed"));
    let mut fields = texts(&["campaign", "objective", "created"]);
    fields.extend(numbers(&["version"]));
    fields.push(required("kind", Schema::Literals(&["measure"])));
    fields.push(required("direction", Schema::Literals(&["down", "up"])));
    fields.push(required(
        "sectors",
        Schema::Record(Box::new(strict(sector))),
    ));
    fields.push(required("concessions", list_of(rebaseline_schema())));
    strict(fields)
}

pub fn decode_measure_ledger(raw: &Value) -> Result<MeasureLedger, String> {
    fits(&measure_ledger_schema(), raw)?;
    version_in(raw, &[2.0])?;
    let sectors = record_of(raw, "sectors", |one| {
        let closed = match field(one, "closed") {
            Some(Value::Null) => None,
            Some(Value::Number(value)) if value.is_finite() => Some(*value),
            _ => return Err(UNDECODABLE.to_owned()),
        };
        Ok(MeasureSectorLedger {
            entered: text(one, "entered"),
            initial: number(one, "initial"),
            recorded: number(one, "recorded"),
            improved: number(one, "improved"),
            closed,
            last_improved: text(one, "lastImproved"),
        })
    });
    let mut decoded = Record::new();
    for (name, one) in sectors.iter() {
        decoded.insert(name, one.clone()?);
    }
    Ok(MeasureLedger {
        campaign: text(raw, "campaign"),
        objective: text(raw, "objective"),
        created: text(raw, "created"),
        direction: text(raw, "direction"),
        sectors: decoded,
        concessions: items(raw, "concessions")
            .iter()
            .map(|one| MeasureConcession {
                sector: text(one, "sector"),
                at: text(one, "at"),
                by: text(one, "by"),
                from: number(one, "from"),
                to: number(one, "to"),
                reason: text(one, "reason"),
            })
            .collect(),
    })
}

pub fn measure_ledger_value(ledger: &MeasureLedger) -> Value {
    object(vec![
        ("version", Some(Value::Number(2.0))),
        ("kind", Some(string("measure"))),
        ("campaign", Some(string(&ledger.campaign))),
        ("objective", Some(string(&ledger.objective))),
        ("created", Some(string(&ledger.created))),
        ("direction", Some(string(&ledger.direction))),
        (
            "sectors",
            Some(ledger.sectors.to_value(|one| {
                object(vec![
                    ("entered", Some(string(&one.entered))),
                    ("initial", Some(Value::Number(one.initial))),
                    ("recorded", Some(Value::Number(one.recorded))),
                    ("improved", Some(Value::Number(one.improved))),
                    (
                        "closed",
                        Some(one.closed.map_or(Value::Null, Value::Number)),
                    ),
                    ("lastImproved", Some(string(&one.last_improved))),
                ])
            })),
        ),
        (
            "concessions",
            Some(Value::Array(
                ledger
                    .concessions
                    .iter()
                    .map(|one| {
                        object(vec![
                            ("sector", Some(string(&one.sector))),
                            ("at", Some(string(&one.at))),
                            ("by", Some(string(&one.by))),
                            ("from", Some(Value::Number(one.from))),
                            ("to", Some(Value::Number(one.to))),
                            ("reason", Some(string(&one.reason))),
                        ])
                    })
                    .collect(),
            )),
        ),
    ])
}

pub fn objective_ledger_value(ledger: &ObjectiveLedger) -> Value {
    match ledger {
        ObjectiveLedger::Holdouts(one) => ledger_value(one),
        ObjectiveLedger::Measure(one) => measure_ledger_value(one),
    }
}

// ---------------------------------------------------------------------------------------------
// The sector record

fn sector_record_schema() -> Schema {
    let mut attestation = texts(&["phase", "reason", "at", "by"]);
    attestation.push(optional("evidence", Schema::String));
    attestation.push(optional("revoked", strict(texts(&["at", "by", "reason"]))));
    let mut note = texts(&["at", "by", "text"]);
    note.push(nullable("phase"));
    let mut fields = texts(&["campaign", "sector", "since"]);
    fields.extend(numbers(&["version"]));
    fields.push(nullable("reached"));
    fields.push(required("attested", list_of(strict(attestation))));
    fields.push(required("notes", list_of(strict(note))));
    strict(fields)
}

fn nullable_text(value: &Value, key: &str) -> Result<Option<String>, String> {
    match field(value, key) {
        Some(Value::Null) => Ok(None),
        Some(Value::String(one)) => Ok(Some(one.clone())),
        _ => Err(UNDECODABLE.to_owned()),
    }
}

pub fn decode_sector_record(raw: &Value) -> Result<SectorRecord, String> {
    fits(&sector_record_schema(), raw)?;
    version_in(raw, &[1.0])?;
    let mut notes = Vec::new();
    for one in items(raw, "notes") {
        notes.push(Note {
            at: text(one, "at"),
            by: text(one, "by"),
            phase: nullable_text(one, "phase")?,
            text: text(one, "text"),
            fresh: false,
        });
    }
    Ok(SectorRecord {
        campaign: text(raw, "campaign"),
        sector: text(raw, "sector"),
        reached: nullable_text(raw, "reached")?,
        since: text(raw, "since"),
        attested: items(raw, "attested")
            .iter()
            .map(|one| Attestation {
                phase: text(one, "phase"),
                reason: text(one, "reason"),
                evidence: text_of(one, "evidence").map(ToOwned::to_owned),
                at: text(one, "at"),
                by: text(one, "by"),
                revoked: field(one, "revoked").map(|two| Revocation {
                    at: text(two, "at"),
                    by: text(two, "by"),
                    reason: text(two, "reason"),
                }),
            })
            .collect(),
        notes,
    })
}

fn text_or_null(value: Option<&String>) -> Value {
    value.map_or(Value::Null, |one| string(one))
}

pub fn sector_record_value(record: &SectorRecord) -> Value {
    let attested = record.attested.iter().map(|one| {
        object(vec![
            ("phase", Some(string(&one.phase))),
            ("reason", Some(string(&one.reason))),
            ("evidence", one.evidence.as_deref().map(string)),
            ("at", Some(string(&one.at))),
            ("by", Some(string(&one.by))),
            (
                "revoked",
                one.revoked.as_ref().map(|two| {
                    object(vec![
                        ("at", Some(string(&two.at))),
                        ("by", Some(string(&two.by))),
                        ("reason", Some(string(&two.reason))),
                    ])
                }),
            ),
        ])
    });
    let notes = record.notes.iter().map(|one| {
        let at = ("at", Some(string(&one.at)));
        let by = ("by", Some(string(&one.by)));
        let phase = ("phase", Some(text_or_null(one.phase.as_ref())));
        let said = ("text", Some(string(&one.text)));
        object(if one.fresh {
            vec![phase, said, by, at]
        } else {
            vec![at, by, phase, said]
        })
    });
    object(vec![
        ("version", Some(Value::Number(1.0))),
        ("campaign", Some(string(&record.campaign))),
        ("sector", Some(string(&record.sector))),
        ("reached", Some(text_or_null(record.reached.as_ref()))),
        ("since", Some(string(&record.since))),
        ("attested", Some(Value::Array(attested.collect()))),
        ("notes", Some(Value::Array(notes.collect()))),
    ])
}

// ---------------------------------------------------------------------------------------------
// The plan

pub fn decode_plan_record(raw: &Value) -> Result<PlanRecord, String> {
    let mut phase = texts(&["id", "hash"]);
    phase.push(required("defined", Schema::Boolean));
    phase.extend(numbers(&["concessions"]));
    let mut fields = texts(&["campaign"]);
    fields.extend(numbers(&["version"]));
    fields.push(required("phases", list_of(strict(phase))));
    fits(&strict(fields), raw)?;
    let version = version_in(raw, &[1.0, 2.0])?;
    Ok(PlanRecord {
        version: if version < 2.0 {
            PlanVersion::One
        } else {
            PlanVersion::Two
        },
        campaign: text(raw, "campaign"),
        phases: items(raw, "phases")
            .iter()
            .map(|one| PlanPhase {
                id: text(one, "id"),
                hash: text(one, "hash"),
                defined: matches!(field(one, "defined"), Some(Value::Bool(true))),
                concessions: number(one, "concessions"),
            })
            .collect(),
    })
}

pub fn plan_record_value(record: &PlanRecord) -> Value {
    let phases = record.phases.iter().map(|one| {
        object(vec![
            ("id", Some(string(&one.id))),
            ("hash", Some(string(&one.hash))),
            ("defined", Some(Value::Bool(one.defined))),
            ("concessions", Some(Value::Number(one.concessions))),
        ])
    });
    object(vec![
        (
            "version",
            Some(Value::Number(match record.version {
                PlanVersion::One => 1.0,
                PlanVersion::Two => 2.0,
            })),
        ),
        ("campaign", Some(string(&record.campaign))),
        ("phases", Some(Value::Array(phases.collect()))),
    ])
}
