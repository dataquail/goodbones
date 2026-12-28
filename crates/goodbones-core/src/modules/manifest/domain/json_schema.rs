//! The published JSON Schemas of a manifest, written from the codec that decodes it
//! ([`Schema`]), so the two cannot disagree. A YAML file names one in a header comment and a JSON
//! file in a `$schema` key; either way an editor completes keys, shows what they are for and
//! flags a misspelled one before the loader ever runs.
//!
//! Three things the codec does not know are added here, since they belong to the passes that run
//! before decoding: the `defs` map, the `{ use }` reference that may stand in for any object, and
//! the `{ include }` that may stand in for any object or list.
//!
//! The files are `schema/*.json` at the repository's root. `goodbones-cli`, which sees every
//! family, holds them to this and rewrites them (`src/schema_tests.rs`).

use serde_json::{Map, Value, json};

use crate::kernel::value::Value as ManifestValue;
use crate::modules::manifest::domain::manifest::{
    MANIFEST_NODE, ManifestExtension, manifest_schema, node_schema,
};
use crate::modules::manifest::domain::schema::{Field, Refinement, Schema};

pub const MANIFEST_SCHEMA_ID: &str =
    "https://dataquail.github.io/goodbones/schema/architecture.schema.json";

/// The schema an included file names: one node of the tree, with the two keys a file of its own
/// may carry at the top.
pub const MANIFEST_NODE_SCHEMA_ID: &str =
    "https://dataquail.github.io/goodbones/schema/architecture-node.schema.json";

const DRAFT: &str = "https://json-schema.org/draft/2020-12/schema";

/// Writes schemas, and collects the recursive ones it meets as definitions.
struct Writer<'f> {
    /// Whether a `use` or an `include` may stand where an object or a list does.
    references: bool,
    /// What the families add to a tree node.
    node_fields: &'f [Field],
    definitions: Map<String, Value>,
}

fn reference(name: &str) -> Value {
    json!({ "$ref": format!("#/$defs/{name}") })
}

/// `value` with its description first, where a reader of the file meets it.
fn describe(value: Value, description: &str) -> Value {
    let mut out = Map::new();
    out.insert("description".to_owned(), json!(description));
    if let Value::Object(object) = value {
        out.extend(object);
    }
    Value::Object(out)
}

fn number(value: f64) -> Value {
    ManifestValue::Number(value).to_serde()
}

impl Writer<'_> {
    fn write(&mut self, schema: &Schema) -> Value {
        if let Schema::Described(inner, description) = schema {
            return describe(self.write(inner), description);
        }
        let bare = self.bare(schema);
        self.admit_references(bare)
    }

    /// An object also as a `use` of a fragment shaped like it, or an `include` of a file holding
    /// one, and a list as an `include` of a file holding one.
    fn admit_references(&self, bare: Value) -> Value {
        if !self.references {
            return bare;
        }
        let of = bare.get("type").and_then(Value::as_str);
        if of == Some("object") && bare.get("properties").is_some() {
            json!({ "anyOf": [reference("Use"), reference("Include"), bare] })
        } else if of == Some("array") {
            json!({ "anyOf": [reference("Include"), bare] })
        } else {
            bare
        }
    }

    fn bare(&mut self, schema: &Schema) -> Value {
        match schema {
            Schema::String => json!({ "type": "string" }),
            Schema::Boolean => json!({ "type": "boolean" }),
            Schema::Finite => json!({ "type": "number" }),
            Schema::Null => json!({ "type": "null" }),
            Schema::Unknown => json!({}),
            Schema::True => json!({ "type": "boolean", "enum": [true] }),
            Schema::Number(only) => json!({ "type": "number", "enum": [number(*only)] }),
            Schema::Literals(literals) => json!({ "type": "string", "enum": literals }),
            Schema::Array(items) => json!({ "type": "array", "items": self.write(items) }),
            Schema::Record(of) => {
                let of = self.write(of);
                // A record of anything is any object, which needs no words for its values.
                if of == json!({}) {
                    json!({ "type": "object" })
                } else {
                    json!({ "type": "object", "additionalProperties": of })
                }
            }
            Schema::KeyedRecord(key, of) => {
                let of = self.write(of);
                // `patternProperties` alone admits any other key beside the matching ones, so
                // it is closed: an id in the wrong shape is flagged as the loader would.
                match self.bare(key).get("pattern").and_then(Value::as_str) {
                    Some(pattern) => json!({
                        "type": "object",
                        "patternProperties": { pattern: of },
                        "additionalProperties": false,
                    }),
                    None => json!({ "type": "object", "additionalProperties": of }),
                }
            }
            Schema::Struct(fields) => self.object(&fields.iter().collect::<Vec<_>>()),
            Schema::Union(members) => {
                let members: Vec<Value> = members.iter().map(|one| self.write(one)).collect();
                json!({ "anyOf": members })
            }
            Schema::Lazy(name, build) => {
                self.define(name, *build);
                reference(name)
            }
            Schema::Refine(inner, refinement) => {
                let mut bare = self.bare(inner);
                refine(&mut bare, refinement);
                bare
            }
            Schema::Described(inner, description) => describe(self.bare(inner), description),
        }
    }

    fn object(&mut self, fields: &[&Field]) -> Value {
        let mut properties = Map::new();
        for field in fields {
            properties.insert(field.name.to_owned(), self.write(&field.schema));
        }
        let required: Vec<&str> = fields
            .iter()
            .filter(|field| !field.optional)
            .map(|field| field.name)
            .collect();
        let mut out = json!({ "type": "object", "properties": properties });
        if let Value::Object(object) = &mut out {
            if !required.is_empty() {
                object.insert("required".to_owned(), json!(required));
            }
            object.insert("additionalProperties".to_owned(), json!(false));
        }
        out
    }

    /// Writes a recursive schema once, under its name. The name is taken before the body is
    /// written, which is what ends the recursion.
    fn define(&mut self, name: &str, build: fn() -> Schema) {
        if self.definitions.contains_key(name) {
            return;
        }
        self.definitions.insert(name.to_owned(), Value::Null);
        let schema = build();
        let written = if name == MANIFEST_NODE {
            let node = self.node(&schema);
            self.admit_references(node)
        } else {
            self.write(&schema)
        };
        self.definitions.insert(name.to_owned(), written);
    }

    /// The object form of a tree node: the core's fields, then each family's.
    fn node(&mut self, schema: &Schema) -> Value {
        let fields: Vec<&Field> = schema.fields().iter().chain(self.node_fields).collect();
        self.object(&fields)
    }
}

/// What JSON Schema can say of a check. A `Filter` is code, and it cannot say that.
fn refine(bare: &mut Value, refinement: &Refinement) {
    let is_list = bare.get("type").and_then(Value::as_str) == Some("array");
    let (keyword, value) = match refinement {
        Refinement::Pattern(source) => ("pattern", json!(source)),
        Refinement::MinLength(least) if is_list => ("minItems", json!(least)),
        Refinement::MinLength(least) => ("minLength", json!(least)),
        Refinement::GreaterThanOrEqualTo(floor) => ("minimum", number(*floor)),
        Refinement::LessThanOrEqualTo(most) => ("maximum", number(*most)),
        Refinement::Whole => ("multipleOf", number(1.0)),
        Refinement::Filter(_) => return,
    };
    if let Value::Object(object) = bare {
        object.insert(keyword.to_owned(), value);
    }
}

/// A document of its own: what names it, then the object `schema` is.
fn document(id: &str, title: &str, description: &str, schema: Value) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert("$schema".to_owned(), json!(DRAFT));
    out.insert("$id".to_owned(), json!(id));
    out.insert("title".to_owned(), json!(title));
    out.insert("description".to_owned(), json!(description));
    if let Value::Object(object) = schema {
        out.extend(object);
    }
    out
}

/// A manifest file's document: the object `schema` is, with the two keys only a file carries, and
/// the definitions it refers to.
fn manifest_document(
    id: &str,
    title: &str,
    description: &str,
    mut schema: Value,
    mut definitions: Map<String, Value>,
) -> Value {
    if let Some(Value::Object(properties)) = schema.get_mut("properties") {
        let own = std::mem::take(properties);
        properties.insert(
            "$schema".to_owned(),
            json!({ "type": "string", "description": "For editors. Ignored by the loader." }),
        );
        properties.insert(
            "defs".to_owned(),
            json!({
                "type": "object",
                "description": "Named fragments, referenced elsewhere in the manifest as `{ use: \"<name>\" }`. A fragment may itself contain `use`. Every file's `defs` share one namespace.",
                "additionalProperties": true,
            }),
        );
        properties.extend(own);
    }
    definitions.insert(
        "Use".to_owned(),
        json!({
            "type": "object",
            "description": "A reference to a fragment under the top-level `defs`. Replaced by a copy of the fragment before the manifest is decoded; any other key written beside `use` overrides the fragment's key of the same name.",
            "properties": { "use": { "type": "string" } },
            "required": ["use"],
        }),
    );
    definitions.insert(
        "Include".to_owned(),
        json!({
            "type": "object",
            "description": "A reference to another YAML or JSON file, relative to this one. Replaced by that file's whole value before the manifest is decoded; a list item naming a file that holds a list is spliced in. Nothing may be written beside `include`.",
            "properties": { "include": { "type": "string" } },
            "required": ["include"],
            "additionalProperties": false,
        }),
    );
    let mut out = document(id, title, description, schema);
    out.insert("$defs".to_owned(), Value::Object(definitions));
    Value::Object(out)
}

fn node_fields_of(families: &[&dyn ManifestExtension]) -> Vec<Field> {
    families.iter().flat_map(|one| one.node_fields()).collect()
}

/// The whole manifest, as a host carrying `families` decodes it.
pub fn manifest_json_schema(families: &[&dyn ManifestExtension]) -> Value {
    let node_fields = node_fields_of(families);
    let mut writer = Writer {
        references: true,
        node_fields: &node_fields,
        definitions: Map::new(),
    };
    let core = manifest_schema();
    let claimed: Vec<Field> = families
        .iter()
        .flat_map(|one| one.manifest_fields())
        .collect();
    let schema = writer.object(&core.fields().iter().chain(&claimed).collect::<Vec<_>>());
    manifest_document(
        MANIFEST_SCHEMA_ID,
        "Architecture manifest",
        "One manifest of a repository's architecture, read by the `goodbones` bin and its language server. See https://dataquail.github.io/goodbones/architecture-rules/manifest/.",
        schema,
        writer.definitions,
    )
}

/// One node of the tree as a file of its own: what a per-package `architecture.yaml` that the
/// root manifest `include`s is shaped like.
pub fn manifest_node_json_schema(families: &[&dyn ManifestExtension]) -> Value {
    let node_fields = node_fields_of(families);
    let mut writer = Writer {
        references: true,
        node_fields: &node_fields,
        definitions: Map::new(),
    };
    writer.define(MANIFEST_NODE, node_schema);
    let schema = writer.node(&node_schema());
    manifest_document(
        MANIFEST_NODE_SCHEMA_ID,
        "Architecture manifest node",
        "One node of an architecture manifest's tree, as a file the manifest includes. See https://dataquail.github.io/goodbones/architecture-rules/manifest/#splitting-the-manifest-include.",
        schema,
        writer.definitions,
    )
}

/// A document with no `use` and no `include`: one this engine prints, or a data file that is no
/// manifest.
pub fn plain_json_schema(id: &str, title: &str, description: &str, schema: &Schema) -> Value {
    let mut writer = Writer {
        references: false,
        node_fields: &[],
        definitions: Map::new(),
    };
    let written = writer.write(schema);
    let mut out = document(id, title, description, written);
    if !writer.definitions.is_empty() {
        out.insert("$defs".to_owned(), Value::Object(writer.definitions));
    }
    Value::Object(out)
}
