//! What a `resolve.scopes` entry for TypeScript may say, as `packages/typescript/src/options.ts`
//! decodes it: `tsconfig` (required), and `extensions`, `conditionNames` and `mainFields`. Each is
//! an `unrs-resolver` option. An unknown key is refused, so a misspelling never builds a resolver
//! on defaults.

use goodbones_core::kernel::errors::ScopeInvalid;
use goodbones_core::ports::ResolveScope;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypescriptScopeOptions {
    pub tsconfig: String,
    pub extensions: Option<Vec<String>>,
    pub condition_names: Option<Vec<String>>,
    pub main_fields: Option<Vec<String>>,
}

fn strings(key: &str, value: &Value) -> Result<Vec<String>, String> {
    let Value::Array(items) = value else {
        return Err(format!("`{key}` must be an array of strings"));
    };

    items
        .iter()
        .map(|item| match item {
            Value::String(text) => Ok(text.clone()),
            Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::Array(_)
            | Value::Object(_) => Err(format!("`{key}` must be an array of strings")),
        })
        .collect()
}

fn decode(options: Option<&Value>) -> Result<TypescriptScopeOptions, String> {
    let empty = serde_json::Map::new();
    let object = match options {
        None => &empty,
        Some(Value::Object(object)) => object,
        Some(_) => return Err("options must be an object".to_owned()),
    };

    let mut decoded = TypescriptScopeOptions {
        tsconfig: String::new(),
        extensions: None,
        condition_names: None,
        main_fields: None,
    };
    let mut tsconfig = None;

    for (key, value) in object {
        match key.as_str() {
            "tsconfig" => match value {
                Value::String(path) => tsconfig = Some(path.clone()),
                Value::Null
                | Value::Bool(_)
                | Value::Number(_)
                | Value::Array(_)
                | Value::Object(_) => return Err("`tsconfig` must be a string".to_owned()),
            },
            "extensions" => decoded.extensions = Some(strings(key, value)?),
            "conditionNames" => decoded.condition_names = Some(strings(key, value)?),
            "mainFields" => decoded.main_fields = Some(strings(key, value)?),
            other => return Err(format!("`{other}` is not a TypeScript resolver option")),
        }
    }

    decoded.tsconfig = tsconfig.ok_or_else(|| "`tsconfig` is missing".to_owned())?;
    Ok(decoded)
}

pub fn decode_typescript_scope_options(
    scope: &ResolveScope,
) -> Result<TypescriptScopeOptions, ScopeInvalid> {
    decode(scope.options.as_ref()).map_err(|issue| ScopeInvalid {
        files: scope.files.source().to_owned(),
        language: scope.language.clone(),
        detail: format!("options do not decode as TypeScript resolver options — {issue}"),
    })
}

#[cfg(test)]
mod tests {
    use goodbones_core::kernel::js_regex::JsRegex;
    use goodbones_core::ports::ResolveScope;
    use serde_json::json;

    use super::decode_typescript_scope_options;

    fn scope(options: Option<serde_json::Value>) -> ResolveScope {
        ResolveScope {
            files: JsRegex::new("^src/").unwrap(),
            language: "typescript".to_owned(),
            options,
        }
    }

    #[test]
    fn decodes_strictly() {
        let decoded = decode_typescript_scope_options(&scope(Some(
            json!({ "tsconfig": "t.json", "mainFields": ["module"] }),
        )))
        .unwrap();
        assert_eq!(decoded.tsconfig, "t.json");
        assert_eq!(decoded.main_fields, Some(vec!["module".to_owned()]));

        assert!(decode_typescript_scope_options(&scope(None)).is_err());
        let refused = decode_typescript_scope_options(&scope(Some(
            json!({ "tsconfig": "t", "conditionName": [] }),
        )))
        .unwrap_err();
        assert!(
            refused.detail.contains("conditionName"),
            "{}",
            refused.detail
        );
    }
}
