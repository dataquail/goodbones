//! The family as the core composes it: its keys, its decode, and its load.

use std::any::Any;

use goodbones_core::kernel::errors::{ConfigInvalid, LoadError};
use goodbones_core::kernel::manifest_path::Segment;
use goodbones_core::kernel::paths;
use goodbones_core::kernel::value::{Object, Value};
use goodbones_core::modules::manifest::domain::filters::Filters;
use goodbones_core::modules::manifest::domain::manifest::{Describe, ManifestExtension};
use goodbones_core::modules::manifest::domain::schema::{Field, check, optional};
use goodbones_core::modules::policy::load::{
    ExtensionContext, LoadedExtension, LoadedPolicy, PolicyExtension,
};
use indexmap::IndexMap;

use crate::modules::manifests::domain::compile::{CompileInput, StatedNode, compile};
use crate::modules::manifests::domain::policy::CargoPolicy;
use crate::modules::manifests::domain::probes::vacuous_rules;
use crate::modules::manifests::domain::spec::{
    CargoSpec, NodeSpec, cargo_node_schema, cargo_schema,
};

const ID: &str = "cargo";

pub struct CargoExtension;

pub fn cargo_extension() -> CargoExtension {
    CargoExtension
}

/// What the manifest asks of the workspace, or `None` when the host did not load the family.
pub fn cargo_of<'p>(policy: &'p LoadedPolicy<'_>) -> Option<&'p CargoPolicy> {
    policy
        .extensions
        .iter()
        .find(|(id, _)| id == ID)
        .and_then(|(_, value)| value.downcast_ref())
}

fn parsed<T: serde::de::DeserializeOwned>(value: &Value) -> Result<T, String> {
    serde_json::from_value(value.to_serde()).map_err(|error| error.to_string())
}

impl ManifestExtension for CargoExtension {
    fn id(&self) -> &str {
        ID
    }

    fn manifest_fields(&self) -> Vec<Field> {
        vec![optional(ID, cargo_schema())]
    }

    fn node_fields(&self) -> Vec<Field> {
        vec![optional(ID, cargo_node_schema())]
    }

    fn decode(&self, slice: &Object, describe: &Describe<'_>) -> Result<Box<dyn Any>, Vec<String>> {
        let Some(value) = slice.get(ID) else {
            return Ok(Box::new(CargoSpec::default()));
        };
        let at = [Segment::from(ID)];
        let mut issues = Vec::new();
        check(&cargo_schema(), value, &at, &mut issues);
        if !issues.is_empty() {
            return Err(issues
                .iter()
                .map(|one| describe(&one.path, &one.message))
                .collect());
        }
        let spec: CargoSpec = parsed(value).map_err(|error| vec![describe(&at, &error)])?;
        Ok(Box::new(spec))
    }
}

impl PolicyExtension for CargoExtension {
    fn load(&self, context: &ExtensionContext<'_, '_, '_>) -> Result<LoadedExtension, LoadError> {
        let refused = |path: &[Segment], detail: &str| {
            LoadError::Config(ConfigInvalid {
                config_path: context.config_path.to_owned(),
                // Indented for the list a decode error is.
                detail: (context.describe)(path, detail).trim_start().to_owned(),
            })
        };
        let default = CargoSpec::default();
        let spec = context
            .spec
            .and_then(|one| one.downcast_ref::<CargoSpec>())
            .unwrap_or(&default);
        let mut nodes = Vec::new();
        for placed in context.nodes {
            let value = placed.fields.get(ID).unwrap_or(&Value::Null);
            let spec: NodeSpec = parsed(value).map_err(|error| refused(&placed.path, &error))?;
            nodes.push(StatedNode { placed, spec });
        }
        let empty = IndexMap::new();
        let policy = compile(&CompileInput {
            spec,
            nodes: &nodes,
            aliases: context.config.aliases.as_ref().unwrap_or(&empty),
            filters: Filters::of(context.config.filters.as_ref()),
            substitutions: context.substitutions,
            policy_file: paths::relative(context.repo_root, context.config_path),
        })
        .map_err(|one| refused(&one.path, &one.detail))?;
        let vacuous = vacuous_rules(&policy);
        let ids = policy.ids.clone();
        Ok(LoadedExtension {
            reads_literals: false,
            value: Box::new(policy),
            vacuous,
            refusals: Vec::new(),
            ids,
        })
    }
}
