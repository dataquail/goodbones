//! What a campaign names that the language of its files cannot produce (ADR 3): refused at load by
//! its probes' paths, and by the host's walk once it has one.

use goodbones_core::kernel::facts::{BindingKind, DeclarationKind};
use goodbones_core::modules::policy::load::{Capabilities, KindRefusal};

use crate::kernel::value::text_of;
use crate::modules::detectors::domain::compile::{
    CompiledCampaign, CompiledDetector, CompiledPerimeter,
};
use crate::modules::manifest::domain::rules::Probes;

/// What a detector names that a language may not produce: each `exports` term's kinds and
/// declaration kinds, and each `members` term's declaration kinds, at any depth.
fn kinds_named(detect: &CompiledDetector) -> Vec<(&'static str, Kind)> {
    match detect {
        CompiledDetector::All(terms) | CompiledDetector::Any(terms) => {
            terms.iter().flat_map(kinds_named).collect()
        }
        CompiledDetector::Not(term) => kinds_named(term),
        CompiledDetector::Exports {
            kinds, declares, ..
        } => kinds
            .iter()
            .flatten()
            .map(|kind| ("exports.kinds", Kind::Binding(*kind)))
            .chain(
                declares
                    .iter()
                    .flatten()
                    .map(|kind| ("exports.declares", Kind::Declaration(*kind))),
            )
            .collect(),
        CompiledDetector::Members { declares, .. } => declares
            .iter()
            .flatten()
            .map(|kind| ("members.declares", Kind::Declaration(*kind)))
            .collect(),
        CompiledDetector::Path { .. }
        | CompiledDetector::Imports { .. }
        | CompiledDetector::Requires(_)
        | CompiledDetector::Content(_)
        | CompiledDetector::Syntax { .. }
        | CompiledDetector::Report(_)
        | CompiledDetector::Fn(_) => Vec::new(),
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Binding(BindingKind),
    Declaration(DeclarationKind),
}

/// Each detector of a campaign with the name a refusal gives it and the probes that prove it.
fn proven(rule: &CompiledCampaign) -> Vec<(String, &CompiledDetector, &Probes)> {
    let mut out: Vec<(String, &CompiledDetector, &Probes)> = Vec::new();
    for objective in &rule.objectives {
        if let Some(detect) = objective.detector() {
            out.push((objective.name.clone(), detect, &objective.probes));
        }
        for detect in objective.measure_detectors() {
            out.push((objective.name.clone(), detect, &objective.probes));
        }
    }
    if let Some(CompiledPerimeter::Match { detect, probes, .. }) = &rule.perimeter {
        out.push((format!("{}/perimeter", rule.name), detect, probes));
    }
    out
}

fn refusals_at(
    capabilities: &Capabilities<'_, '_>,
    name: &str,
    detect: &CompiledDetector,
    path: &str,
) -> Vec<KindRefusal> {
    kinds_named(detect)
        .into_iter()
        .filter_map(|(field, kind)| match kind {
            Kind::Binding(kind) => capabilities.refuse_binding(name, field, kind, path),
            Kind::Declaration(kind) => capabilities.refuse_declaration(name, field, kind, path),
        })
        .collect()
}

/// The kind refusals a campaign's detectors earn at its probes' paths: the first check, at load.
pub(super) fn kind_refusals_at_probes(
    capabilities: &Capabilities<'_, '_>,
    rules: &[CompiledCampaign],
) -> Vec<KindRefusal> {
    let mut out: Vec<KindRefusal> = Vec::new();
    for rule in rules {
        for (name, detect, probes) in proven(rule) {
            for probe in probes.fires.iter().chain(&probes.ignores) {
                let path = text_of(probe, "path").unwrap_or("");
                for one in refusals_at(capabilities, &name, detect, path) {
                    if !out.contains(&one) {
                        out.push(one);
                    }
                }
            }
        }
    }
    out
}

/// The second check, once the host has walked the tree: each campaign's detectors against the
/// language of every walked file in its scope.
pub fn kind_refusals_over(
    capabilities: &Capabilities<'_, '_>,
    rules: &[CompiledCampaign],
    files: &[String],
) -> Vec<KindRefusal> {
    let mut out: Vec<KindRefusal> = Vec::new();
    for rule in rules {
        let detectors = proven(rule);
        for file in files {
            if !rule.scope.iter().any(|pattern| pattern.test(file)) {
                continue;
            }
            for (name, detect, _) in &detectors {
                for one in refusals_at(capabilities, name, detect, file) {
                    if !out.contains(&one) {
                        out.push(one);
                    }
                }
            }
        }
    }
    out
}
