//! Which file an `import` names. Only a relative one, only a regular file, and only inside the
//! repository once every symlink is followed.

use std::sync::Arc;

use goodbones_core::kernel::paths;
use goodbones_core::kernel::value::json_quote;
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::Declared;
use rquickjs::{Ctx, Exception, Module};

use super::shared::Shared;
use crate::bounds::MODULE_BYTES;
use crate::ports::ModuleFiles;

/// What an entry module's name ends with: the module a manifest names, rather than one another
/// module imports.
pub(crate) const ENTRY: &str = "?entry";

/// The real path a module's name stands for.
fn real_of(name: &str) -> &str {
    name.strip_suffix(ENTRY).unwrap_or(name)
}

/// The real path of a file, when it is inside `root` once every symlink is followed. Both are
/// absolute, and `root` is real already.
pub(crate) fn contained(files: &dyn ModuleFiles, root: &str, path: &str) -> Result<String, String> {
    // One sentence whether the file is missing or lies outside: an `import()` a module catches
    // would otherwise tell it which files this machine has.
    let refused =
        || format!("'{path}' names no file inside the repository, once symlinks are followed");
    let real = files.real_path(path).map_err(|_| refused())?;
    let folder = format!("{}/", root.trim_end_matches('/'));
    if real.starts_with(&folder) {
        Ok(real)
    } else {
        Err(refused())
    }
}

/// Notes a module before it is looked for: one that is not there, or is reached through a symlink,
/// is another once what stands at any of its names is.
pub(crate) fn note_names(shared: &Shared, files: &dyn ModuleFiles, path: &str) {
    for name in files.names_of(path) {
        let stamp = files.stamp(&name);
        shared.note_loaded(&name, stamp);
    }
}

/// A module's text. `kind` is the `type` its import was written with.
pub(crate) fn source_of(
    files: &dyn ModuleFiles,
    real: &str,
    kind: Option<&str>,
) -> Result<String, String> {
    let extension = paths::extension(real);
    match (extension.as_str(), kind) {
        (".mjs" | ".js", None) | (".json", Some("json")) => {}
        (".json", None) => {
            return Err(format!(
                "'{real}' is JSON, which is imported `with {{ type: \"json\" }}`"
            ));
        }
        (".cjs", _) => {
            return Err(format!(
                "'{real}' is CommonJS, and this engine runs ES modules only: write it as a `.mjs` module with `export`"
            ));
        }
        (".ts" | ".mts" | ".cts" | ".tsx" | ".jsx", _) => {
            return Err(format!(
                "'{real}' is not JavaScript, and this engine strips no types: write it as a `.mjs` module"
            ));
        }
        (_, Some(kind)) => {
            return Err(format!(
                "'{real}' cannot be imported with the type {}",
                json_quote(kind)
            ));
        }
        (_, None) => return Err(format!("'{real}' is not a `.mjs` or `.js` module")),
    }
    files
        .read(real, MODULE_BYTES)
        .map_err(|error| format!("Cannot load module '{real}': {error}"))
}

pub(crate) fn declare<'js>(
    ctx: &Ctx<'js>,
    name: &str,
    text: &str,
) -> rquickjs::Result<Module<'js, Declared>> {
    Module::declare(ctx.clone(), name, text)
}

pub(crate) struct SiblingResolver {
    pub root: String,
    pub files: Arc<dyn ModuleFiles>,
    pub shared: Arc<Shared>,
}

impl Resolver for SiblingResolver {
    fn resolve<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        base: &str,
        name: &str,
        _attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        let from = real_of(base);
        let refuse = |detail: String| Exception::throw_message(ctx, &detail);
        if !(name.starts_with("./") || name.starts_with("../")) {
            return Err(refuse(format!(
                "Cannot import {} from {from}: a goodbones module imports only its relative siblings (`./…`, `../…`), never a package, a `node:` module or an absolute path",
                json_quote(name)
            )));
        }
        if name.contains(['?', '#', '%']) {
            return Err(refuse(format!(
                "Cannot import {} from {from}: name the file plainly, with no query, fragment or escape",
                json_quote(name)
            )));
        }
        let path = paths::resolve(&paths::dirname(from), name);
        note_names(&self.shared, self.files.as_ref(), &path);
        contained(self.files.as_ref(), &self.root, &path)
            .map_err(|detail| refuse(format!("{detail}, imported from {from}")))
    }
}

pub(crate) struct SiblingLoader {
    pub files: Arc<dyn ModuleFiles>,
    pub shared: Arc<Shared>,
}

impl Loader for SiblingLoader {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        name: &str,
        attributes: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<Module<'js, Declared>> {
        let kind = match &attributes {
            Some(one) => one.get_type()?,
            None => None,
        };
        self.shared.note_loaded(name, self.files.stamp(name));
        let text = source_of(self.files.as_ref(), name, kind.as_deref())
            .map_err(|detail| Exception::throw_message(ctx, &detail))?;
        if kind.is_some() {
            // Parsed here rather than by the module's `JSON.parse`, which another module may have
            // replaced. Node drops a byte order mark too.
            let value = ctx.json_parse(text.strip_prefix('\u{feff}').unwrap_or(&text))?;
            let module = declare(ctx, name, "export default import.meta.value;")?;
            module.meta()?.set("value", value)?;
            return Ok(module);
        }
        declare(ctx, name, &text)
    }
}
