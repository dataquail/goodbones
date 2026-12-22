//! The authoring surface of the family (`manifest/spec.ts` and `load/decode.ts`): the `campaigns`
//! map and the `ledger` path, decoded with the core's schema interpreter so every refusal carries
//! the issue Effect would, in its order, rendered through the `describe` the core hands over.

use goodbones_core::kernel::manifest_path::{ManifestPath, Segment};
use goodbones_core::kernel::value::{Object, Value};
use goodbones_core::modules::manifest::domain::manifest::{
    BINDING_KINDS, CONVENTIONS, DECLARATION_KINDS, Describe, globs,
};
use goodbones_core::modules::manifest::domain::schema::{
    Field, Refinement, Schema, check, optional, required,
};

use crate::kernel::value::{field, has, number_of};

/// Where the ledgers are written when the manifest names no `ledger`.
pub const DEFAULT_LEDGER_DIR: &str = ".architecture-campaigns";

const KEBAB_ID: &str = "^[a-z0-9]+(?:-[a-z0-9]+)*$";
const DURATION: &str = "^\\d+[dh]$";

fn array(item: Schema) -> Schema {
    Schema::Array(Box::new(item))
}

fn strings() -> Schema {
    array(Schema::String)
}

fn kebab_id() -> Schema {
    Schema::Refine(Box::new(Schema::String), Refinement::Pattern(KEBAB_ID))
}

fn import_probe_target() -> Schema {
    Schema::Union(vec![
        Schema::String,
        Schema::Struct(vec![required("external", Schema::String)]),
        Schema::Struct(vec![required("builtin", Schema::String)]),
    ])
}

fn surface_convention() -> Schema {
    Schema::Union(vec![
        Schema::Literals(CONVENTIONS),
        Schema::Struct(vec![required("regex", Schema::String)]),
    ])
}

fn path_term() -> Schema {
    Schema::Struct(vec![
        required("file", globs()),
        optional("fileNot", globs()),
        optional("subject", Schema::Finite),
        optional("convention", surface_convention()),
    ])
}

fn imports_term() -> Schema {
    Schema::Struct(vec![
        required("resolves", import_probe_target()),
        optional("symbols", strings()),
    ])
}

fn exports_term() -> Schema {
    Schema::Struct(vec![
        optional("name", globs()),
        optional("kinds", array(Schema::Literals(BINDING_KINDS))),
        optional("declares", array(Schema::Literals(DECLARATION_KINDS))),
        optional("reexport", Schema::Boolean),
    ])
}

fn members_term() -> Schema {
    Schema::Struct(vec![
        required("subject", Schema::Literals(&["members", "calls"])),
        optional("name", globs()),
        optional("in", globs()),
        optional("declares", array(Schema::Literals(DECLARATION_KINDS))),
    ])
}

fn capture_narrowing() -> Schema {
    Schema::Struct(vec![
        optional("regex", Schema::String),
        optional(
            "binding",
            Schema::Struct(vec![
                required("resolves", import_probe_target()),
                optional("member", strings()),
            ]),
        ),
    ])
}

/// The keys of a `syntax` term that belong to the engine's rule; `where` is the one that does not.
pub const SYNTAX_RULE_KEYS: [&str; 11] = [
    "pattern", "kind", "regex", "nthChild", "inside", "has", "precedes", "follows", "all", "any",
    "not",
];

fn syntax_term() -> Schema {
    let mut fields: Vec<Field> = SYNTAX_RULE_KEYS
        .iter()
        .map(|key| optional(key, Schema::Unknown))
        .collect();
    fields.push(optional(
        "where",
        Schema::Record(Box::new(capture_narrowing())),
    ));
    Schema::Struct(fields)
}

fn report_sources() -> Schema {
    Schema::Union(vec![
        Schema::String,
        Schema::Refine(Box::new(strings()), Refinement::MinLength(1)),
    ])
}

fn report_term_issues(value: &Value) -> Vec<(ManifestPath, String)> {
    let mut issues = Vec::new();
    if has(value, "command") == has(value, "file") {
        issues.push((
            Vec::new(),
            "a report term names exactly one of `command` (a program to run) and `file` (a report already written)".to_owned(),
        ));
    }
    if field(value, "format").and_then(Value::as_str) == Some("regex") && !has(value, "pattern") {
        issues.push((
            vec![Segment::from("pattern")],
            "a `regex` report term needs a `pattern` with named groups `file` and `line`"
                .to_owned(),
        ));
    }
    issues
}

/// The report formats a `report` term reads.
pub const REPORT_FORMATS: &[&str] = &["tsc", "eslint", "oxlint", "regex"];

fn report_term() -> Schema {
    Schema::Refine(
        Box::new(Schema::Struct(vec![
            optional("command", report_sources()),
            optional("file", report_sources()),
            required("format", Schema::Literals(REPORT_FORMATS)),
            optional("pattern", Schema::String),
            optional("codes", strings()),
            optional("codesNot", strings()),
        ])),
        Refinement::Filter(report_term_issues),
    )
}

fn detector_ref() -> Schema {
    Schema::Lazy("Detector", detector_schema)
}

/// `DetectorSpec`: each object carries exactly one term key.
pub fn detector_schema() -> Schema {
    Schema::Union(vec![
        Schema::Struct(vec![required("all", array(detector_ref()))]),
        Schema::Struct(vec![required("any", array(detector_ref()))]),
        Schema::Struct(vec![required("not", detector_ref())]),
        Schema::Struct(vec![required("path", path_term())]),
        Schema::Struct(vec![required("imports", imports_term())]),
        Schema::Struct(vec![required("exports", exports_term())]),
        Schema::Struct(vec![required("members", members_term())]),
        Schema::Struct(vec![required("requires", strings())]),
        Schema::Struct(vec![required(
            "content",
            Schema::Struct(vec![required("regex", Schema::String)]),
        )]),
        Schema::Struct(vec![required("syntax", syntax_term())]),
        Schema::Struct(vec![required("report", report_term())]),
        Schema::Struct(vec![required("fn", Schema::String)]),
    ])
}

fn probe_diagnostic() -> Schema {
    Schema::Struct(vec![
        required("line", Schema::Finite),
        optional("column", Schema::Finite),
        optional("code", Schema::String),
        optional("message", Schema::String),
    ])
}

fn campaign_probe() -> Schema {
    Schema::Struct(vec![
        required("path", Schema::String),
        optional("source", Schema::String),
        optional("edges", Schema::Record(Box::new(import_probe_target()))),
        optional("files", strings()),
        optional("report", array(probe_diagnostic())),
        optional("value", Schema::Finite),
    ])
}

fn campaign_probes() -> Schema {
    Schema::Struct(vec![
        required("fires", array(campaign_probe())),
        optional("ignores", array(campaign_probe())),
    ])
}

fn sector_term() -> Schema {
    Schema::Union(vec![
        Schema::Struct(vec![required("has", detector_ref())]),
        Schema::Struct(vec![required("oneRoot", Schema::True)]),
        Schema::Struct(vec![required("oneHost", globs())]),
    ])
}

fn measure_source() -> Schema {
    Schema::Union(vec![
        Schema::Struct(vec![required("lines", Schema::True)]),
        Schema::Struct(vec![required("files", Schema::True)]),
        Schema::Struct(vec![required("report", report_term())]),
        Schema::Struct(vec![required("fn", Schema::String)]),
    ])
}

fn measure() -> Schema {
    Schema::Union(vec![
        measure_source(),
        Schema::Struct(vec![required(
            "ratio",
            Schema::Struct(vec![
                required("of", measure_source()),
                required("per", measure_source()),
                optional("scale", Schema::Finite),
            ]),
        )]),
        Schema::Struct(vec![
            required("command", Schema::String),
            optional("pattern", Schema::String),
        ]),
    ])
}

const ON_AHEAD: &[&str] = &["advise", "ratchet", "ignore"];
const ON_TOUCH: &[&str] = &["advise", "ratchet", "paydown"];

/// Whether any source of the measure is one a probe must prove: a report or a function.
fn measure_needs_probe(measure: &Value) -> bool {
    let sources: Vec<&Value> = match field(measure, "ratio") {
        Some(ratio) => [field(ratio, "of"), field(ratio, "per")]
            .into_iter()
            .flatten()
            .collect(),
        None => vec![measure],
    };
    sources
        .iter()
        .any(|one| has(one, "report") || has(one, "fn"))
}

fn fires_count(objective: &Value) -> usize {
    field(objective, "probes")
        .and_then(|probes| field(probes, "fires"))
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}

fn objective_issues(objective: &Value) -> Vec<(ManifestPath, String)> {
    let mut issues: Vec<(ManifestPath, String)> = Vec::new();
    let at = |key: &str| vec![Segment::from(key)];
    let named = ["match", "sector", "measure"]
        .iter()
        .filter(|key| has(objective, key))
        .count();
    if named != 1 {
        issues.push((
            Vec::new(),
            "an objective names exactly one of `match` (a detector over each file), `sector` (a term over the sector's files) and `measure` (a number per sector)".to_owned(),
        ));
    }
    if let Some(measure) = field(objective, "measure") {
        if has(objective, "holdout") {
            issues.push((
                at("holdout"),
                "a `measure` objective holds nothing out: it is a number, so drop `holdout`"
                    .to_owned(),
            ));
        }
        if !has(objective, "direction") {
            issues.push((
                at("direction"),
                "a `measure` objective states which way is better: `direction: down` or `direction: up`".to_owned(),
            ));
        }
        if has(measure, "command") && has(objective, "probes") {
            issues.push((
                at("probes"),
                "a `command` measure is a number about the repository, which no probe of one file can stand in for: drop `probes`".to_owned(),
            ));
        } else if measure_needs_probe(measure) && fires_count(objective) == 0 {
            issues.push((
                at("probes"),
                "a `measure` with a `report` or `fn` source carries `probes.fires`: at least one file it must measure above zero".to_owned(),
            ));
        }
        return issues;
    }
    for key in ["direction", "tolerance", "target"] {
        if has(objective, key) {
            issues.push((at(key), format!("`{key}` belongs to a `measure` objective")));
        }
    }
    let holdout = field(objective, "holdout").and_then(Value::as_str);
    if holdout.is_none() {
        issues.push((
            at("holdout"),
            "an objective with `match` or `sector` says what one holdout is: `holdout: file`, `declaration`, `match` or `sector`".to_owned(),
        ));
    }
    if has(objective, "sector") && holdout.is_some_and(|one| one != "sector") {
        issues.push((
            at("holdout"),
            "a `sector` objective's holdout is the sector: write `holdout: sector`".to_owned(),
        ));
    }
    if has(objective, "match") && holdout == Some("sector") {
        issues.push((
            at("holdout"),
            "a `match` objective's holdout is `file`, `declaration` or `match`".to_owned(),
        ));
    }
    if has(objective, "match") && fires_count(objective) == 0 {
        issues.push((
            at("probes"),
            "a `match` objective carries `probes.fires`: at least one source it must report, as every rule proves it can fire".to_owned(),
        ));
    }
    issues
}

fn objective() -> Schema {
    Schema::Refine(
        Box::new(Schema::Struct(vec![
            optional("intent", Schema::String),
            optional("how", Schema::String),
            optional(
                "holdout",
                Schema::Literals(&["file", "declaration", "match", "sector"]),
            ),
            optional("match", detector_ref()),
            optional("sector", sector_term()),
            optional("measure", measure()),
            optional("direction", Schema::Literals(&["down", "up"])),
            optional(
                "tolerance",
                Schema::Refine(
                    Box::new(Schema::Finite),
                    Refinement::GreaterThanOrEqualTo(0.0),
                ),
            ),
            optional("target", Schema::Finite),
            optional("until", kebab_id()),
            optional("over", Schema::Literals(&["shared"])),
            optional("onAhead", Schema::Literals(ON_AHEAD)),
            optional("probes", campaign_probes()),
        ])),
        Refinement::Filter(objective_issues),
    )
}

fn perimeter() -> Schema {
    Schema::Union(vec![
        Schema::Literals(&["file", "nx"]),
        Schema::Struct(vec![required("glob", globs())]),
        Schema::Struct(vec![
            required("marker", globs()),
            optional(
                "probes",
                Schema::Struct(vec![
                    optional("fires", globs()),
                    optional("ignores", globs()),
                ]),
            ),
        ]),
        Schema::Struct(vec![
            required("match", detector_ref()),
            optional("holdout", Schema::Literals(&["declaration", "match"])),
            required("probes", campaign_probes()),
        ]),
    ])
}

fn phase() -> Schema {
    Schema::Struct(vec![
        required("id", kebab_id()),
        optional("intent", Schema::String),
        optional("objectives", array(kebab_id())),
        optional("attested", Schema::Boolean),
        optional("onTouch", Schema::Literals(ON_TOUCH)),
        optional("onAhead", Schema::Literals(ON_AHEAD)),
        optional("grows", array(kebab_id())),
        optional("endState", Schema::Record(Box::new(Schema::Unknown))),
        optional(
            "concessions",
            array(Schema::Struct(vec![
                required("reason", Schema::String),
                required("at", Schema::String),
                optional("by", Schema::String),
            ])),
        ),
    ])
}

fn campaign() -> Schema {
    Schema::Struct(vec![
        optional("title", Schema::String),
        optional("why", Schema::String),
        optional("how", Schema::String),
        optional("owner", Schema::String),
        optional(
            "scope",
            Schema::Union(vec![
                globs(),
                Schema::Struct(vec![
                    required("path", globs()),
                    optional("extensions", strings()),
                ]),
            ]),
        ),
        optional("legacy", globs()),
        optional("shared", globs()),
        optional("perimeter", perimeter()),
        optional("onTouch", Schema::Literals(ON_TOUCH)),
        optional("onAhead", Schema::Literals(ON_AHEAD)),
        optional("phases", array(phase())),
        optional("endState", Schema::Record(Box::new(Schema::Unknown))),
        required(
            "objectives",
            Schema::KeyedRecord(Box::new(kebab_id()), Box::new(objective())),
        ),
        optional(
            "staleAfter",
            Schema::Refine(Box::new(Schema::String), Refinement::Pattern(DURATION)),
        ),
        optional("onComplete", Schema::Literals(&["keep", "remove"])),
    ])
}

/// `CampaignsManifest`: the slice of the manifest this family owns.
pub fn campaigns_manifest_fields() -> Vec<Field> {
    vec![
        optional(
            "campaigns",
            Schema::KeyedRecord(Box::new(kebab_id()), Box::new(campaign())),
        ),
        optional("ledger", Schema::String),
    ]
}

/// What the family decoded: the `campaigns` map as written (validated), and the ledger folder.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CampaignsSpec {
    /// Each campaign by its id, in the manifest's order.
    pub campaigns: Vec<(String, Value)>,
    pub ledger: Option<String>,
}

/// The family's first shape, refused by name: the decoder's own message for it would be a wall
/// of union issues.
fn legacy_campaigns_issue(campaigns: Option<&Value>) -> Option<String> {
    match campaigns? {
        Value::Array(_) => Some(
            "`campaigns` is a list. A campaign is now a map keyed by its id, and what a campaign used to be — a detector with a ledger — is one of its `objectives`: write `campaigns: { <id>: { objectives: { <objective>: { holdout, match, probes } } } }`, with `unit` renamed `holdout` and `detect` renamed `match`.".to_owned(),
        ),
        Value::Object(object) => object.iter().find_map(|(id, campaign)| {
            (campaign.as_object().is_some() && has(campaign, "detect") && !has(campaign, "objectives")).then(|| {
                format!(
                    "campaign \"{id}\" carries a `detect` and no `objectives`. A campaign owns its objectives, each a detector with a ledger: move `detect` (now `match`), `unit` (now `holdout`) and `probes` under `objectives: {{ <objective>: … }}`."
                )
            })
        }),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => None,
    }
}

/// `decodeCampaigns`: every issue, each rendered through `describe`.
pub fn decode_campaigns(
    slice: &Object,
    describe: &Describe<'_>,
) -> Result<CampaignsSpec, Vec<String>> {
    if let Some(legacy) = legacy_campaigns_issue(slice.get("campaigns")) {
        return Err(vec![describe(&[Segment::from("campaigns")], &legacy)]);
    }
    let value = Value::Object(slice.clone());
    let mut issues = Vec::new();
    check(
        &Schema::Struct(campaigns_manifest_fields()),
        &value,
        &[],
        &mut issues,
    );
    if !issues.is_empty() {
        return Err(issues
            .iter()
            .map(|one| describe(&one.path, &one.message))
            .collect());
    }
    let campaigns = match slice.get("campaigns") {
        Some(Value::Object(object)) => object
            .iter()
            .map(|(id, campaign)| (id.clone(), campaign.clone()))
            .collect(),
        _ => Vec::new(),
    };
    Ok(CampaignsSpec {
        campaigns,
        ledger: slice
            .get("ledger")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
    })
}

/// `durationMs`: `30d` or `12h` in milliseconds. The schema has already refused any other shape.
pub fn duration_ms(duration: &str) -> f64 {
    let amount: f64 = duration
        .get(..duration.len().saturating_sub(1))
        .and_then(|digits| digits.parse().ok())
        .unwrap_or(0.0);
    amount
        * if duration.ends_with('h') {
            3_600_000.0
        } else {
            86_400_000.0
        }
}

/// A probe's `value`, read for the lowering.
pub fn probe_value(probe: &Value) -> Option<f64> {
    number_of(probe, "value")
}
