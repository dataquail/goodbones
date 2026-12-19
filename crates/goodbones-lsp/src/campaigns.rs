//! The seam the `campaigns` family arrives through (#172). This host composes no campaigns yet: a
//! manifest that has the family's keys is loaded with them set aside, and the editor is told so on
//! the key, rather than the whole policy refused as the CLI refuses it. Refusing would leave a
//! repository that runs a campaign with no diagnostics at all.
//!
//! The keys are set aside the way any family the core does not own takes its keys: by a
//! `PolicyExtension` that claims them. This one decodes nothing and loads nothing. With #172, the
//! host composes the family's own extension in its place, and its holdouts become diagnostics.

use std::any::Any;

use goodbones_core::kernel::errors::LoadError;
use goodbones_core::kernel::value::{Object, Value};
use goodbones_core::modules::manifest::domain::manifest::{Describe, ManifestExtension};
use goodbones_core::modules::policy::load::{ExtensionContext, LoadedExtension, PolicyExtension};

/// The keys the family claims.
pub const CAMPAIGN_KEYS: [&str; 2] = ["campaigns", "ledger"];

/// How this host composes the family.
pub trait CampaignsHost {
    /// The extensions the policy is loaded with.
    fn extensions(&self) -> Vec<&dyn PolicyExtension>;
    /// The keys of a manifest this host does not enforce, in the order the manifest wrote them.
    fn set_aside(&self, manifest: &Value) -> Vec<String>;
    /// What the editor is told on a key set aside.
    fn notice(&self, key: &str) -> String;
}

/// The family, not composed: its keys are claimed and set aside.
pub struct CampaignsNone;

impl ManifestExtension for CampaignsNone {
    fn id(&self) -> &str {
        "campaigns"
    }

    fn manifest_keys(&self) -> Vec<String> {
        CAMPAIGN_KEYS.iter().map(|key| (*key).to_owned()).collect()
    }

    fn decode(&self, _: &Object, _: &Describe<'_>) -> Result<Box<dyn Any>, Vec<String>> {
        Ok(Box::new(()))
    }
}

impl PolicyExtension for CampaignsNone {
    fn load(&self, _: &ExtensionContext<'_, '_, '_>) -> Result<LoadedExtension, LoadError> {
        Ok(LoadedExtension {
            value: Box::new(()),
            vacuous: Vec::new(),
            refusals: Vec::new(),
        })
    }
}

impl CampaignsHost for CampaignsNone {
    fn extensions(&self) -> Vec<&dyn PolicyExtension> {
        vec![self]
    }

    fn set_aside(&self, manifest: &Value) -> Vec<String> {
        let Value::Object(object) = manifest else {
            return Vec::new();
        };
        object
            .keys()
            .filter(|key| CAMPAIGN_KEYS.contains(&key.as_str()))
            .cloned()
            .collect()
    }

    fn notice(&self, key: &str) -> String {
        format!(
            "`{key}` belongs to the campaigns family, which this language server does not carry yet: campaign diagnostics arrive with #172 of epic #162. The rest of the manifest is enforced."
        )
    }
}

#[cfg(test)]
mod tests {
    use goodbones_core::kernel::value::Value;

    use super::{CampaignsHost, CampaignsNone};

    #[test]
    fn names_the_familys_keys_it_sets_aside() {
        let manifest = Value::from_serde(&serde_json::json!({
            "ledger": ".x", "tree": {}, "campaigns": {}
        }));
        assert_eq!(CampaignsNone.set_aside(&manifest), ["ledger", "campaigns"]);
    }
}
