//! The published shape of `conformance --json` ([`Snapshot`]), as a schema with what each field
//! means. It is a wire format: a pull-request check compares two of them, an agent reads one
//! before it edits, and a service that keeps history stores them. A test holds it to the struct
//! that is printed, key for key.

use serde_json::Value;

use crate::kernel::violation::ViolationKind;
use crate::modules::manifest::domain::json_schema::plain_json_schema;
use crate::modules::manifest::domain::schema::{Field, Schema, described, optional, required};
use crate::modules::policy::domain::report::SNAPSHOT_VERSION;

#[cfg(doc)]
use crate::modules::policy::domain::report::Snapshot;

pub const SNAPSHOT_SCHEMA_ID: &str =
    "https://dataquail.github.io/goodbones/schema/conformance.schema.json";

/// The document at [`SNAPSHOT_SCHEMA_ID`].
pub fn snapshot_json_schema() -> Value {
    plain_json_schema(
        SNAPSHOT_SCHEMA_ID,
        "Conformance snapshot",
        "How far a repository's tree is from its architecture manifest, as `goodbones conformance --json` reports it. See https://dataquail.github.io/goodbones/architecture-rules/enforcement/conformance/.",
        &snapshot_schema(),
    )
}

fn array(item: Schema) -> Schema {
    Schema::Array(Box::new(item))
}

fn nullable(schema: Schema) -> Schema {
    Schema::Union(vec![schema, Schema::Null])
}

fn path() -> Schema {
    described("Repo-relative, with forward slashes.", Schema::String)
}

fn unresolved_imports() -> Field {
    required(
        "unresolved",
        described(
            "Imports the resolver could not turn into a file. Every rule about one enforces nothing.",
            array(unresolved()),
        ),
    )
}

/// The files that were not parsed, present only where there are some.
fn unparsed_files(says: &'static str) -> Field {
    optional("unparsed", described(says, array(path())))
}

/// The files a node states a rule over and no pack reads, present only where there are some.
fn unread_files() -> Field {
    let folder = Schema::Struct(vec![
        required(
            "folder",
            described(
                "The folder that holds the files, repo-relative. `.` is the root.",
                Schema::String,
            ),
        ),
        required(
            "node",
            described(
                "The node that states the rules, by the keys that lead to it as the manifest writes them.",
                Schema::String,
            ),
        ),
        required(
            "rules",
            described(
                "Its rules that select one of the files.",
                array(Schema::String),
            ),
        ),
        optional(
            "language",
            described(
                "The pack a scope hands the files to, which reads none of their ending. Absent where no scope covers them.",
                Schema::String,
            ),
        ),
        required("files", described("The files, sorted.", array(path()))),
    ]);
    optional(
        "unread",
        described(
            "Files that a node's own `imports`, `members` or `surface` selects and no pack reads, by folder and node. Those rules judged nothing there. Some are of an ending the manifest reaches no pack for, and are not counted in `files`. Absent when there are none.",
            array(folder),
        ),
    )
}

fn manifest() -> Schema {
    let identity = Schema::Struct(vec![
        required(
            "path",
            described(
                "The file the policy was read from — the root file, when split with `include`.",
                Schema::String,
            ),
        ),
        required(
            "sha256",
            described(
                "A hash of that file's bytes, so two snapshots can say whether the policy changed between them.",
                Schema::String,
            ),
        ),
    ]);
    described(
        "The policy this snapshot was taken against — the repository's own, or the one `--against` named.",
        identity,
    )
}

fn family_coverage() -> Schema {
    Schema::Struct(vec![
        required(
            "covered",
            described("Files this family reaches.", Schema::Finite),
        ),
        required(
            "total",
            described(
                "Files the limits count: those walked, less the ones under `limits.outside`.",
                Schema::Finite,
            ),
        ),
        optional(
            "floor",
            described(
                "The fraction the manifest's `limits.coverage` states for this family, when it states one.",
                Schema::Finite,
            ),
        ),
        optional(
            "ceiling",
            described(
                "The most files this family may leave unreached (`total - covered`), as the manifest's `limits.unreached` states it, when it states one.",
                Schema::Finite,
            ),
        ),
    ])
}

fn coverage() -> Schema {
    Schema::Struct(vec![
        required("imports", family_coverage()),
        required("structure", family_coverage()),
        required("members", family_coverage()),
        required("surface", family_coverage()),
        required("graph", family_coverage()),
    ])
}

fn measure_count() -> Schema {
    Schema::Struct(vec![
        required(
            "count",
            described("What the measure counts today.", Schema::Finite),
        ),
        optional(
            "ceiling",
            described(
                "The count the manifest's `limits.conformance` states for this measure, when it states one.",
                Schema::Finite,
            ),
        ),
    ])
}

fn conformance() -> Schema {
    Schema::Struct(vec![
        required("residue", measure_count()),
        required("vacant", measure_count()),
        required("slack", measure_count()),
        required("concentration", measure_count()),
    ])
}

fn residue() -> Schema {
    Schema::Struct(vec![
        required(
            "files",
            described("Files no family reaches, sorted.", array(path())),
        ),
        required(
            "folders",
            described(
                "Folders every walked file of which is residue, each the topmost such folder.",
                array(path()),
            ),
        ),
    ])
}

fn vacancy() -> Schema {
    Schema::Struct(vec![
        required(
            "node",
            described(
                "The manifest node, or the key of a `graph` rule.",
                Schema::String,
            ),
        ),
        required(
            "allowances",
            described(
                "Distinct entries the node wrote, `allow` and `external` together.",
                Schema::Finite,
            ),
        ),
        optional(
            "requires",
            described(
                "The place of an entry of `requires`, `<node>/requires-<index>`, where that is what selects no file and not the node's allowlist.",
                Schema::String,
            ),
        ),
        optional(
            "members",
            described(
                "The place of an entry of `members`, `<node>/members-<index>`, where that is what is about no file: its `files` select none that its `except` leaves in.",
                Schema::String,
            ),
        ),
        optional(
            "surface",
            described(
                "The place of an entry of `surface`, `<node>/surface-<index>`, where that is what is about no file: its `files` select none that its `except` leaves in.",
                Schema::String,
            ),
        ),
        optional(
            "lines",
            described(
                "The place of an entry of `lines`, `<node>/lines-<index>`, where that is what selects no file.",
                Schema::String,
            ),
        ),
        optional(
            "graph",
            described(
                "The rule of `graph`, where that is what selects no file: `node` is then its key.",
                Schema::String,
            ),
        ),
    ])
}

fn violation() -> Schema {
    Schema::Struct(vec![
        required(
            "fingerprint",
            described(
                "kind|rule|file|subject — line-independent, so it survives edits to the file it names; the baseline's key.",
                Schema::String,
            ),
        ),
        required("kind", Schema::Literals(ViolationKind::WORDS)),
        required(
            "ruleName",
            described(
                "The manifest node path the rule was lowered from.",
                Schema::String,
            ),
        ),
        required("file", path()),
        required(
            "subject",
            described(
                "The other end of the violated relationship — the resolved target, the restricted symbol, the missing sibling — or null when the file alone is the violation.",
                nullable(Schema::String),
            ),
        ),
        required("message", Schema::String),
        required(
            "baselined",
            described(
                "Carried by the baseline, so `check` does not fail on it.",
                Schema::Boolean,
            ),
        ),
        required(
            "ledgered",
            described(
                "For a campaign hit: carried by the objective's ledger, so `check` does not fail on it.",
                Schema::Boolean,
            ),
        ),
        optional(
            "objective",
            described(
                "For a campaign hit: the objective that fired.",
                Schema::String,
            ),
        ),
        optional(
            "sector",
            described(
                "For a campaign hit: the sector the hit falls in.",
                Schema::String,
            ),
        ),
        optional(
            "entry",
            described(
                "For a campaign hit: its ledger entry, relative to the sector's root.",
                Schema::String,
            ),
        ),
    ])
}

fn unresolved() -> Schema {
    Schema::Struct(vec![
        required("file", path()),
        required("specifier", Schema::String),
        required("detail", Schema::String),
    ])
}

fn baseline() -> Schema {
    Schema::Struct(vec![required(
        "size",
        described("Entries in the baseline file.", Schema::Finite),
    )])
}

fn slack() -> Schema {
    Schema::Struct(vec![
        required(
            "node",
            described(
                "The manifest node that wrote the entry — or, when `fragment` is set, the `defs` fragment it was written in.",
                Schema::String,
            ),
        ),
        required(
            "kind",
            described(
                "`allow` is a path glob under `imports.allow`; `external` a package name under `imports.external`.",
                Schema::Literals(&["allow", "external"]),
            ),
        ),
        required(
            "entry",
            described(
                "The entry as written, after alias expansion.",
                Schema::String,
            ),
        ),
        optional(
            "fragment",
            described(
                "Present when the entry arrived through `use`. The nodes that referenced the fragment wrote one word, so the entry is reported once, against the fragment, rather than once per node.",
                Schema::String,
            ),
        ),
        optional(
            "of",
            described(
                "With `fragment`: how many non-vacant nodes were granted the entry through it. None of them uses it.",
                Schema::Finite,
            ),
        ),
    ])
}

fn concentration() -> Schema {
    Schema::Struct(vec![
        required(
            "fragment",
            described(
                "The `defs` fragment the entry was written in.",
                Schema::String,
            ),
        ),
        required(
            "kind",
            described(
                "`allow` is a path glob under `imports.allow`; `external` a package name under `imports.external`.",
                Schema::Literals(&["allow", "external"]),
            ),
        ),
        required(
            "entry",
            described(
                "The entry as written, after alias expansion.",
                Schema::String,
            ),
        ),
        required(
            "usedAt",
            described(
                "Nodes granted the entry through the fragment that use it.",
                Schema::Finite,
            ),
        ),
        required(
            "of",
            described(
                "Non-vacant nodes granted the entry through the fragment.",
                Schema::Finite,
            ),
        ),
    ])
}

fn adoption() -> Schema {
    Schema::Struct(vec![
        required(
            "unrestricted",
            described(
                "Nodes that say `unrestricted: true`.",
                array(Schema::String),
            ),
        ),
        required(
            "partial",
            described("Nodes that say `partial: true`.", array(Schema::String)),
        ),
    ])
}

fn measure() -> Schema {
    Schema::Struct(vec![
        required(
            "direction",
            described("Which way is better.", Schema::Literals(&["down", "up"])),
        ),
        required(
            "value",
            described(
                "The number measured now, every sector in window summed.",
                Schema::Finite,
            ),
        ),
        required(
            "recorded",
            described(
                "The number the ledger holds the sectors to, summed: the best `objectives clear` has written, plus conceded rises.",
                Schema::Finite,
            ),
        ),
        required(
            "target",
            described(
                "The value at which the objective is met, or `null` for a standing measure that only ratchets.",
                nullable(Schema::Finite),
            ),
        ),
        required(
            "tolerance",
            described(
                "How far either side of the record still counts as at it.",
                Schema::Finite,
            ),
        ),
    ])
}

fn objective() -> Schema {
    Schema::Struct(vec![
        required(
            "id",
            described(
                "The objective's id; its ledger is `<ledger>/<campaign>/<objective>.json`.",
                Schema::String,
            ),
        ),
        required(
            "phase",
            described(
                "The phase naming the objective, or `null` for one no phase names — in window everywhere.",
                nullable(Schema::String),
            ),
        ),
        required(
            "initial",
            described(
                "Holdouts recorded as each sector entered the window, summed.",
                Schema::Finite,
            ),
        ),
        required(
            "allowed",
            described(
                "Holdouts added since by `objectives concede` or a re-baseline, each with a concession.",
                Schema::Finite,
            ),
        ),
        required(
            "count",
            described(
                "Holdouts in the ledger now, every sector summed.",
                Schema::Finite,
            ),
        ),
        required(
            "cleared",
            described(
                "Holdouts removed by `objectives clear` because they stopped firing.",
                Schema::Finite,
            ),
        ),
        required(
            "closed",
            described(
                "Holdouts still firing when a sector left the window — not progress.",
                Schema::Finite,
            ),
        ),
        optional(
            "over",
            described(
                "Present on an objective read over the campaign's shared files — a prerequisite — which is ledgered there alone.",
                Schema::Literals(&["shared"]),
            ),
        ),
        required(
            "entered",
            described(
                "How many sectors the ledger has recorded in the objective's window, closed ones included.",
                Schema::Finite,
            ),
        ),
        required(
            "progress",
            described(
                "`1 - count / (initial + allowed - closed)`: how much of everything ever ledgered has been paid down. `null` while no sector has entered the objective's window: nothing has been asked yet, which is not the same as done.",
                nullable(Schema::Finite),
            ),
        ),
        required(
            "lastCleared",
            described(
                "When a holdout last left the ledger, ISO 8601 — the stall clock's reading; `null` with no ledger.",
                nullable(Schema::String),
            ),
        ),
        required(
            "concessions",
            described(
                "How many times a count was allowed to go up.",
                Schema::Finite,
            ),
        ),
        required(
            "complete",
            described(
                "No holdouts remain; for a scalar objective, every sector is at its target.",
                Schema::Boolean,
            ),
        ),
        required(
            "ledgered",
            described(
                "Whether a ledger exists. An objective with none has been declared and not yet cleared.",
                Schema::Boolean,
            ),
        ),
        optional(
            "measure",
            described(
                "For a scalar objective: the number, where the holdout counts above are all 0.",
                measure(),
            ),
        ),
    ])
}

fn phase() -> Schema {
    Schema::Struct(vec![
        required("id", described("The phase's id.", Schema::String)),
        required(
            "defined",
            described(
                "Whether the phase names criteria. An open phase has only an intent, and is last.",
                Schema::Boolean,
            ),
        ),
        required(
            "attested",
            described(
                "Whether the phase is attested: no objective sees it done, and a sector leaves it by `campaigns attest`.",
                Schema::Boolean,
            ),
        ),
        required(
            "sectors",
            described(
                "How many sectors are derived to stand at this phase.",
                Schema::Finite,
            ),
        ),
    ])
}

fn sector() -> Schema {
    Schema::Struct(vec![
        required(
            "name",
            described(
                "The sector's identity, as its perimeter names it.",
                Schema::String,
            ),
        ),
        required(
            "phase",
            described(
                "The phase the sector is derived to stand at, or `null` when it is past the last one.",
                nullable(Schema::String),
            ),
        ),
        required(
            "reached",
            described(
                "The furthest phase the sector's record says it has reached; `null` before its first `clear`.",
                nullable(Schema::String),
            ),
        ),
        required(
            "files",
            described("How many files the sector claims.", Schema::Finite),
        ),
        required(
            "position",
            described(
                "Where the sector stands on the ladder: the phases behind it, plus the share of its current phase that is paid. From 0 to the campaign's `steps`.",
                Schema::Finite,
            ),
        ),
        required(
            "residue",
            described(
                "One dimension per objective in window for the sector: its holdouts there, or a scalar's distance to its target, never summed.",
                Schema::Record(Box::new(Schema::Finite)),
            ),
        ),
        required(
            "stalled",
            described(
                "Holdouts remain for the sector and nothing has been cleared, attested or noted within `staleAfter`.",
                Schema::Boolean,
            ),
        ),
    ])
}

fn legacy() -> Schema {
    Schema::Struct(vec![
        required(
            "files",
            described("Files in the scope no sector claims.", Schema::Finite),
        ),
        required(
            "holdouts",
            described(
                "Holdouts in the legacy, under the first phase's objectives — where a holdout moved out of a sector lands.",
                Schema::Finite,
            ),
        ),
    ])
}

fn shared() -> Schema {
    Schema::Struct(vec![
        required(
            "files",
            described(
                "Files in the scope the campaign's `shared` names.",
                Schema::Finite,
            ),
        ),
        required(
            "holdouts",
            described(
                "Holdouts of the objectives read over the shared: the prerequisites not yet met.",
                Schema::Finite,
            ),
        ),
    ])
}

fn plan() -> Schema {
    Schema::Struct(vec![
        required(
            "refined",
            described(
                "Phases refined since the last `clear`: an open phase that gained criteria, or a new one. Free.",
                array(Schema::String),
            ),
        ),
        required(
            "changed",
            described(
                "Defined phases whose definition changed since the last `clear` — what a reviewer reads every time.",
                array(Schema::String),
            ),
        ),
        required(
            "unreceipted",
            described(
                "Changed phases carrying no new concession; `check` fails on them.",
                array(Schema::String),
            ),
        ),
    ])
}

fn campaign() -> Schema {
    Schema::Struct(vec![
        required(
            "id",
            described(
                "The campaign's id; its ledgers are under `<ledger>/<id>/`.",
                Schema::String,
            ),
        ),
        optional(
            "title",
            described("The campaign's title, when it states one.", Schema::String),
        ),
        optional(
            "owner",
            described(
                "Who is running the campaign, as the manifest names them.",
                Schema::String,
            ),
        ),
        required(
            "count",
            described(
                "Holdouts across every objective and sector.",
                Schema::Finite,
            ),
        ),
        required(
            "progress",
            described(
                "For a campaign with phases: its sectors' positions on the ladder, averaged, over its `steps` — so it rises as sectors advance and never falls when one enters a phase. For one with none: cleared over everything ever ledgered, across its objectives.",
                Schema::Finite,
            ),
        ),
        required(
            "steps",
            described(
                "How many defined phases the ladder has; 0 for a campaign with no phases. A sector at the open phase has taken every step.",
                Schema::Finite,
            ),
        ),
        required(
            "objectives",
            described("Every objective, in manifest order.", array(objective())),
        ),
        required(
            "phases",
            described(
                "The ladder, in order, with how many sectors stand at each phase.",
                array(phase()),
            ),
        ),
        required(
            "sectors",
            described(
                "Every sector the perimeter births, by name.",
                array(sector()),
            ),
        ),
        required(
            "legacy",
            described(
                "The unclaimed remainder of the scope, which stands at the first phase and is not a sink.",
                legacy(),
            ),
        ),
        optional(
            "shared",
            described(
                "The files every sector shares, on no phase and in no sector. Absent from a campaign that declares none.",
                shared(),
            ),
        ),
        required(
            "plan",
            described(
                "What changed in the plan, refinements and changes apart.",
                plan(),
            ),
        ),
        required(
            "stalled",
            described(
                "Holdouts remain and nothing has been cleared, attested or noted within the campaign's `staleAfter`.",
                Schema::Boolean,
            ),
        ),
        required(
            "complete",
            described(
                "No holdouts remain in any objective, and every scalar with a target has reached it.",
                Schema::Boolean,
            ),
        ),
        required(
            "onComplete",
            described(
                "What the manifest asks once complete: keep the campaign as a guard, or remove it.",
                Schema::Literals(&["keep", "remove"]),
            ),
        ),
        required(
            "ledgered",
            described("Whether every objective has a ledger.", Schema::Boolean),
        ),
        unparsed_files(
            "The files that hold the campaign: goodbones could not parse everything in them, and what the campaign counts may depend on that. Its numbers may be wrong, and no ledger of it is written meanwhile. Absent when there are none.",
        ),
    ])
}

pub fn snapshot_schema() -> Schema {
    Schema::Struct(vec![
        required(
            "version",
            described(
                "The shape of this document.",
                Schema::Number(f64::from(SNAPSHOT_VERSION)),
            ),
        ),
        required("manifest", manifest()),
        required("roots", described("The directories walked.", array(path()))),
        required("files", described("Files walked.", Schema::Finite)),
        required(
            "outside",
            described(
                "Walked files under the manifest's `limits.outside`: judged by every rule, and left out of `coverage` and `residue`.",
                Schema::Finite,
            ),
        ),
        required(
            "ok",
            described(
                "What `check` would exit with: true when no reportable violation, unresolved import, unparsed file, unread file under a rule, stale baseline entry or coverage shortfall exists.",
                Schema::Boolean,
            ),
        ),
        required(
            "coverage",
            described(
                "Per family, how many walked files it reaches. Structure counts enumerated folders only.",
                coverage(),
            ),
        ),
        required(
            "conformance",
            described(
                "Per measure, the count `check` holds to the manifest's `limits.conformance`: residue files, vacant nodes, slack allowances, and fragment entries used at fewer than half the nodes granted them. The lists below name what each counts.",
                conformance(),
            ),
        ),
        required(
            "residue",
            described(
                "What the policy has nothing to say about. A file in an open folder under no allowlist is claimed, not policed, and counts.",
                residue(),
            ),
        ),
        required(
            "vacant",
            described(
                "Nodes that state an import allowlist and select no walked file, in manifest order. Every allowance on one is unused by construction, so none is counted as slack; the node is a tier declared ahead of its first file, or a pattern that no longer matches. Residue is files no node reaches; this is nodes no file reaches.",
                array(vacancy()),
            ),
        ),
        required(
            "violations",
            described(
                "Every finding, baselined ones included, ordered so the ones cheapest to fix come first: by the height of the violated target in the import graph, leaves first.",
                array(violation()),
            ),
        ),
        unresolved_imports(),
        unparsed_files(
            "Files that could not be parsed, sorted. No rule saw what they import, declare, call or export, so what is measured here may be wrong. Absent when there are none.",
        ),
        unread_files(),
        required(
            "stale",
            described(
                "Baseline entries the code no longer produces. Empty while a file is unparsed or unread: an entry about code that was not read is not fixed.",
                array(Schema::String),
            ),
        ),
        required(
            "baseline",
            described(
                "The debt the policy is carrying. The ratchet: it may only shrink.",
                baseline(),
            ),
        ),
        required(
            "cycles",
            described(
                "Strongly connected components of more than one file, or a file importing itself, anywhere in the walked graph — in a cycles rule's scope or not.",
                Schema::Finite,
            ),
        ),
        required(
            "slack",
            described(
                "Allowances no observed import uses, in manifest order, vacant nodes excluded. A manifest inferred from the tree has none on the day it is written; every entry here is permission nothing needs. An entry that arrived through `use` is reported once, against the fragment, and only when no node granted it uses it.",
                array(slack()),
            ),
        ),
        required(
            "concentration",
            described(
                "Fragment entries used at some of the nodes granted them and not the rest. Not slack — the fragment's line is needed somewhere — but a per-file permission written as a many-node allowance, which is what an allowlist widened to make one build green looks like.",
                array(concentration()),
            ),
        ),
        required(
            "adoption",
            described(
                "The tiers that said \"not tightened yet\", by name; `limits` caps how many may.",
                adoption(),
            ),
        ),
        required(
            "campaigns",
            described(
                "Every campaign the manifest declares, in manifest order, with its burn-down. Campaign hits are not counted in `coverage` or `residue`: a campaign is scoped by construction.",
                array(campaign()),
            ),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::snapshot_json_schema;
    use crate::kernel::violation::ViolationKind;
    use crate::modules::manifest::domain::rules::{Adoption, AllowanceKind};
    use crate::modules::policy::domain::edges::UnresolvedEdge;
    use crate::modules::policy::domain::report::{
        ConformanceReport, CoverageReport, FamilyCoverageReport, MeasureCount, ReportedViolation,
        Residue, SNAPSHOT_VERSION, Snapshot, SnapshotBaseline, SnapshotCampaign,
        SnapshotConcentration, SnapshotMeasure, SnapshotObjective, SnapshotPhase, SnapshotPlan,
        SnapshotRemainder, SnapshotSector, SnapshotSlack, SnapshotVacancy, manifest_identity,
    };
    use crate::modules::policy::domain::unread::{Stated, UnreadFolder};

    fn some<T>(filled: bool, value: T) -> Option<T> {
        filled.then_some(value)
    }

    fn campaign(filled: bool) -> SnapshotCampaign {
        let text = || "x".to_owned();
        let measure = SnapshotMeasure {
            direction: "down".to_owned(),
            value: 1.0,
            recorded: 1.5,
            target: some(filled, 0.0),
            tolerance: 0.0,
        };
        let remainder = SnapshotRemainder {
            files: 1,
            holdouts: 0,
        };
        SnapshotCampaign {
            id: text(),
            title: some(filled, text()),
            owner: some(filled, text()),
            count: 1,
            progress: 0.5,
            steps: 1,
            objectives: vec![SnapshotObjective {
                id: text(),
                phase: some(filled, text()),
                initial: 1.0,
                allowed: 0.0,
                count: 1,
                cleared: 0.0,
                closed: 0.0,
                over: some(filled, "shared".to_owned()),
                entered: 1,
                progress: some(filled, 0.5),
                last_cleared: some(filled, text()),
                concessions: 0,
                complete: false,
                ledgered: true,
                measure: some(filled, measure),
            }],
            phases: vec![SnapshotPhase {
                id: text(),
                defined: true,
                attested: false,
                sectors: 1,
            }],
            sectors: vec![SnapshotSector {
                name: text(),
                phase: some(filled, text()),
                reached: some(filled, text()),
                files: 1,
                position: 0.5,
                residue: serde_json::Map::from_iter([("an-objective".to_owned(), json!(1))]),
                stalled: false,
            }],
            legacy: remainder.clone(),
            shared: some(filled, remainder),
            plan: SnapshotPlan {
                refined: vec![text()],
                changed: vec![text()],
                unreceipted: vec![text()],
            },
            stalled: false,
            complete: false,
            on_complete: "keep".to_owned(),
            ledgered: true,
            unparsed: some(filled, text()).into_iter().collect(),
        }
    }

    /// A snapshot with something in every list, and in every optional field when `filled`.
    fn snapshot(filled: bool) -> Snapshot {
        let text = || "x".to_owned();
        let family = || FamilyCoverageReport {
            covered: 1,
            total: 2,
            floor: some(filled, 0.5),
            ceiling: some(filled, 1.0),
        };
        let measure = || MeasureCount {
            count: 1,
            ceiling: some(filled, 1.0),
        };
        Snapshot {
            version: SNAPSHOT_VERSION,
            manifest: manifest_identity("architecture.yaml", None),
            roots: vec![text()],
            files: 1,
            outside: 0,
            ok: false,
            coverage: CoverageReport {
                imports: family(),
                structure: family(),
                members: family(),
                surface: family(),
                graph: family(),
            },
            conformance: ConformanceReport {
                residue: measure(),
                vacant: measure(),
                slack: measure(),
                concentration: measure(),
            },
            residue: Residue {
                files: vec![text()],
                folders: vec![text()],
            },
            vacant: vec![SnapshotVacancy {
                node: text(),
                allowances: 1,
                requires: some(filled, text()),
                members: some(filled, text()),
                surface: some(filled, text()),
                lines: some(filled, text()),
                graph: some(filled, text()),
            }],
            violations: vec![ReportedViolation {
                kind: ViolationKind::Cargo,
                rule_name: text(),
                message: text(),
                file: text(),
                subject: some(filled, text()),
                fingerprint: text(),
                baselined: false,
                ledgered: false,
                objective: some(filled, text()),
                sector: some(filled, text()),
                entry: some(filled, text()),
            }],
            unresolved: vec![UnresolvedEdge {
                file: text(),
                specifier: text(),
                detail: text(),
            }],
            unparsed: some(filled, text()).into_iter().collect(),
            unread: some(
                filled,
                UnreadFolder {
                    folder: text(),
                    node: text(),
                    rules: vec![text()],
                    language: some(filled, text()),
                    files: vec![text()],
                    stated: Stated::default(),
                    exempt: Vec::new(),
                    excepted: Vec::new(),
                },
            )
            .into_iter()
            .collect(),
            stale: vec![text()],
            baseline: SnapshotBaseline { size: 1 },
            cycles: 0,
            slack: vec![SnapshotSlack {
                node: text(),
                kind: AllowanceKind::External,
                entry: text(),
                fragment: some(filled, text()),
                of: some(filled, 2),
            }],
            concentration: vec![SnapshotConcentration {
                fragment: text(),
                kind: AllowanceKind::Allow,
                entry: text(),
                used_at: 1,
                of: 2,
            }],
            adoption: Adoption {
                unrestricted: vec![text()],
                partial: vec![text()],
            },
            campaigns: vec![campaign(filled)],
        }
    }

    fn sorted(mut keys: Vec<String>) -> Vec<String> {
        keys.sort();
        keys
    }

    /// Holds every object of `value` to the keys its schema names: all of them, or the required.
    fn same_keys(at: &str, value: &Value, schema: &Value, filled: bool) {
        if let Value::Array(items) = value {
            for item in items {
                same_keys(&format!("{at}[]"), item, &schema["items"], filled);
            }
        }
        let (Value::Object(object), Value::Object(properties)) = (value, &schema["properties"])
        else {
            return;
        };
        let named = if filled {
            properties.keys().cloned().collect()
        } else {
            serde_json::from_value(schema["required"].clone()).unwrap()
        };
        let printed = sorted(object.keys().cloned().collect());
        assert_eq!(printed, sorted(named), "{at}");
        for (key, item) in object {
            same_keys(&format!("{at}.{key}"), item, &properties[key], filled);
        }
    }

    #[test]
    fn the_schema_is_the_shape_of_the_struct_that_is_printed() {
        let schema = snapshot_json_schema();
        let validator = jsonschema::validator_for(&schema).unwrap();
        for filled in [true, false] {
            let printed = serde_json::to_value(snapshot(filled)).unwrap();
            let refused: Vec<String> = validator
                .iter_errors(&printed)
                .map(|error| format!("{}: {error}", error.instance_path()))
                .collect();
            assert!(refused.is_empty(), "{refused:#?}");
            same_keys("snapshot", &printed, &schema, filled);
        }
    }

    #[test]
    fn it_refuses_another_version_an_unknown_kind_and_a_key_it_does_not_name() {
        let validator = jsonschema::validator_for(&snapshot_json_schema()).unwrap();
        let with = |edit: fn(&mut Value)| {
            let mut printed = serde_json::to_value(snapshot(true)).unwrap();
            edit(&mut printed);
            validator.is_valid(&printed)
        };
        assert!(with(|_| {}));
        assert!(!with(|one| one["version"] = json!(1)));
        assert!(!with(|one| one["violations"][0]["kind"] = json!("imports")));
        assert!(!with(|one| one["campaigns"][0]["velocity"] = json!(1)));
        assert!(!with(|one| one["slack"][0]["kind"] = json!("deny")));
    }

    #[test]
    fn every_top_level_field_says_what_it_is() {
        let schema = snapshot_json_schema();
        for (name, field) in schema["properties"].as_object().unwrap() {
            assert!(field["description"].is_string(), "{name}");
        }
    }
}
