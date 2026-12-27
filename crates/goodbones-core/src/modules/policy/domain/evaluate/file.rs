//! One file through every per-file family, in the order the TypeScript CLI's `collectFindings`
//! (`packages/cli/src/findings.ts`) runs them: the loop the CLI's whole-tree pass, the language
//! server and the per-file use-case share, so they share one order of violations.

use std::borrow::Borrow;
use std::collections::HashSet;

use crate::kernel::facts::{MemberSubject, SourceFacts};
use crate::kernel::js_regex::JsRegex;
use crate::kernel::violation::Violation;
use crate::modules::policy::domain::edges::{ObservedEdge, UnresolvedEdge};
use crate::modules::policy::domain::evaluate::exports::evaluate_selected_bindings;
use crate::modules::policy::domain::evaluate::imports::counted_of_resolved_edge;
use crate::modules::policy::domain::evaluate::members::evaluate_member_site;
use crate::modules::policy::domain::evaluate::structure::{Texts, evaluate_structure};
use crate::modules::policy::domain::evaluate::surface::evaluate_surface;
use crate::modules::policy::domain::exports::{CompiledExportRule, export_rules_selecting};
use crate::modules::policy::domain::imports::{CompiledImportRule, rules_selecting};
use crate::modules::policy::domain::members::{
    CompiledMemberRule, member_rules_selecting, said_in,
};
use crate::modules::policy::domain::structure::CompiledStructure;
use crate::modules::policy::domain::surface::{
    CompiledSurfaceRule, surface_rules_selecting, top_level,
};
use crate::ports::{FileSystem, ModuleResolver};

/// The compiled rules of the per-file families.
#[derive(Debug, Clone, Copy)]
pub struct PerFileRules<'a> {
    pub imports: &'a [CompiledImportRule],
    pub exports: &'a [CompiledExportRule],
    pub members: &'a [CompiledMemberRule],
    pub surface: &'a [CompiledSurfaceRule],
    pub structure: &'a CompiledStructure,
}

/// `resolve.unresolved` and `resolve.ignoreUnresolved`: whether an edge nobody can resolve is
/// reported, and the specifiers that are not.
#[derive(Debug, Clone, Copy)]
pub struct UnresolvedPolicy<'a> {
    /// `unresolved: off`.
    pub off: bool,
    pub ignore: &'a [JsRegex],
}

/// What one file contributes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileFindings {
    pub violations: Vec<Violation>,
    /// What an import that is written more than once breaks each further time, and each further string
    /// with a name that is reported.
    pub repeated: Vec<Violation>,
    pub unresolved: Vec<UnresolvedEdge>,
    pub edges: Vec<ObservedEdge>,
}

/// Evaluates one file. `facts` is asked at most once, and only when a rule of a family that
/// reads facts selects the file, so a host's cache decides whether the file is parsed. `texts`
/// are asked for a file only where a rule reads its text.
///
/// The order is the oracle's: structure, then the surface, then each member site, then per
/// specifier the import (resolved only when an import rule selects the file) and the bindings.
/// An unresolved specifier is reported only when an import rule selects the file, and an `exports`
/// rule skips it silently, as the TypeScript engine does.
pub fn evaluate_file<F, S>(
    rules: PerFileRules<'_>,
    unresolved: UnresolvedPolicy<'_>,
    file_system: &dyn FileSystem,
    resolver: &dyn ModuleResolver,
    file: &str,
    texts: &Texts<'_>,
    facts: F,
) -> FileFindings
where
    F: FnOnce() -> S,
    S: Borrow<SourceFacts>,
{
    let mut findings = FileFindings {
        violations: evaluate_structure(rules.structure, file_system, texts, file),
        ..FileFindings::default()
    };

    let imports = rules_selecting(rules.imports, file);
    let exports = export_rules_selecting(rules.exports, file);
    let members = member_rules_selecting(rules.members, file);
    let surface = surface_rules_selecting(rules.surface, file);
    if imports.is_empty() && exports.is_empty() && members.is_empty() && surface.is_empty() {
        return findings;
    }

    let held = facts();
    let facts: &SourceFacts = held.borrow();

    findings
        .violations
        .extend(evaluate_surface(&surface, file, top_level(facts)));
    let mut in_texts = HashSet::new();
    for site in said_in(facts) {
        let broken = evaluate_member_site(&members, (file_system, texts), file, site);
        if site.subject != MemberSubject::Literals {
            findings.violations.extend(broken);
            continue;
        }
        // A file says the same name in many strings, and that is one finding.
        for one in broken {
            if in_texts.insert((one.rule_name.clone(), one.subject.clone())) {
                findings.violations.push(one);
            } else {
                findings.repeated.push(one);
            }
        }
    }

    for specifier in &facts.specifiers {
        if !imports.is_empty() {
            match resolver.resolve(file, specifier) {
                Err(failure) => {
                    if !unresolved.off
                        && !unresolved
                            .ignore
                            .iter()
                            .any(|pattern| pattern.test(specifier))
                    {
                        findings.unresolved.push(UnresolvedEdge {
                            file: file.to_owned(),
                            specifier: specifier.clone(),
                            detail: failure.detail,
                        });
                    }
                    continue;
                }
                Ok(target) => {
                    let pulled = facts.pulled(specifier);
                    for (broken, times) in counted_of_resolved_edge(&imports, file, &target, pulled)
                    {
                        let again = std::iter::repeat_n(&broken, times.saturating_sub(1));
                        findings.repeated.extend(again.cloned());
                        findings.violations.push(broken);
                    }
                    findings.edges.push(ObservedEdge {
                        importer: file.to_owned(),
                        target,
                    });
                }
            }
        }
        let bound = facts.bindings.get(specifier).map_or(&[][..], Vec::as_slice);
        if let Ok(exported) = evaluate_selected_bindings(&exports, resolver, file, specifier, bound)
        {
            findings
                .violations
                .extend(exported.into_iter().map(|one| one.violation));
        }
    }

    findings
}
