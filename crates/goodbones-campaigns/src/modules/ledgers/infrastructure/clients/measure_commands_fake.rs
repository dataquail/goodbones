//! Commands answered from a table; one it does not hold could not be run. It counts what it was
//! asked, since a command is run once however many sectors ask.

use std::cell::RefCell;

use indexmap::IndexMap;

use crate::modules::ledgers::domain::ports::clients::MeasureCommandsClient;

#[derive(Default)]
pub struct MeasureCommandsFake {
    pub outputs: IndexMap<String, String>,
    pub asked: RefCell<Vec<String>>,
}

impl MeasureCommandsClient for MeasureCommandsFake {
    fn output_of(&self, command: &str) -> Option<String> {
        self.asked.borrow_mut().push(command.to_owned());
        self.outputs.get(command).cloned()
    }
}
