//! A manifest written as a JavaScript module. Running one is not the core's: the host fills this
//! with its embedded runtime, and a host without one refuses a module manifest with a sentence.

use crate::kernel::value::Value;

/// What a module manifest evaluated to.
#[derive(Debug, Clone, PartialEq)]
pub struct ModuleManifest {
    /// The module's default export, or its namespace when it has none, as plain data. A function
    /// written inline in a `fn` term is replaced by the name its runtime knows it by.
    pub value: Value,
    /// How many functions were replaced by a name. What writes a manifest as data
    /// (`migrate`) cannot write one that holds any.
    pub inline_functions: usize,
}

pub trait ModuleReader {
    /// Evaluates the module at an absolute path, as it is on disk now, or says why it cannot.
    fn read_module(&self, config_path: &str) -> Result<ModuleManifest, String>;
}
