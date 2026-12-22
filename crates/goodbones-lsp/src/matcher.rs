//! The syntax matcher, remembering what it found. A campaign's `syntax` term is asked of every
//! file in its scope at each evaluation, and an evaluation follows every edit: a file whose text
//! has not moved answers from the last time, and is not parsed again.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use goodbones_campaigns::infrastructure::syntax_matcher_live::AstGrepMatcher;
use goodbones_core::ports::syntax_matcher::{
    Position, QueryFailed, QueryLimits, SyntaxMatch, SyntaxMatcher, SyntaxRuleInvalid, SyntaxTree,
};

/// What one text answered: each rule, by its JSON, and each position's declaration.
#[derive(Default)]
struct Answers {
    text: String,
    found: RefCell<HashMap<String, Vec<SyntaxMatch>>>,
    anchors: RefCell<HashMap<Position, Option<String>>>,
}

pub(crate) struct RememberingMatcher<M> {
    inner: Rc<M>,
    files: RefCell<HashMap<String, Rc<Answers>>>,
}

impl RememberingMatcher<AstGrepMatcher> {
    pub(crate) fn typescript() -> Self {
        Self::over(AstGrepMatcher::typescript())
    }
}

impl<M> RememberingMatcher<M> {
    fn over(inner: M) -> Self {
        Self {
            inner: Rc::new(inner),
            files: RefCell::new(HashMap::new()),
        }
    }
}

/// One file, parsed only when something new is asked of it.
struct Tree<M> {
    file: String,
    answers: Rc<Answers>,
    inner: Rc<M>,
    parsed: OnceCell<Option<Box<dyn SyntaxTree>>>,
}

impl<M: SyntaxMatcher> Tree<M> {
    fn tree(&self) -> Option<&dyn SyntaxTree> {
        self.parsed
            .get_or_init(|| self.inner.parse(&self.file, &self.answers.text))
            .as_deref()
    }
}

/// The tree of a text the matcher will not parse a second time: it holds nothing.
struct Bare;

impl SyntaxTree for Bare {
    fn find_all(&self, _: &serde_json::Value) -> Result<Vec<SyntaxMatch>, SyntaxRuleInvalid> {
        Ok(Vec::new())
    }

    fn find_within(
        &self,
        _: &serde_json::Value,
        _: &QueryLimits<'_>,
    ) -> Result<Vec<SyntaxMatch>, QueryFailed> {
        Ok(Vec::new())
    }

    fn shared(&self) -> Arc<dyn SyntaxTree + Send + Sync> {
        Arc::new(Self)
    }

    fn anchor_at(&self, _: Position) -> Option<String> {
        None
    }
}

impl<M: SyntaxMatcher> SyntaxTree for Tree<M> {
    fn find_all(&self, rule: &serde_json::Value) -> Result<Vec<SyntaxMatch>, SyntaxRuleInvalid> {
        let key = rule.to_string();
        if let Some(known) = self.answers.found.borrow().get(&key) {
            return Ok(known.clone());
        }
        let found = match self.tree() {
            Some(tree) => tree.find_all(rule)?,
            None => Vec::new(),
        };
        self.answers.found.borrow_mut().insert(key, found.clone());
        Ok(found)
    }

    /// Not remembered: whether it is answered at all depends on the limits, and on the time.
    fn find_within(
        &self,
        rule: &serde_json::Value,
        limits: &QueryLimits<'_>,
    ) -> Result<Vec<SyntaxMatch>, QueryFailed> {
        self.tree()
            .map_or_else(|| Ok(Vec::new()), |tree| tree.find_within(rule, limits))
    }

    fn shared(&self) -> Arc<dyn SyntaxTree + Send + Sync> {
        self.tree()
            .map_or_else(|| Arc::new(Bare) as _, SyntaxTree::shared)
    }

    fn anchor_at(&self, position: Position) -> Option<String> {
        if let Some(known) = self.answers.anchors.borrow().get(&position) {
            return known.clone();
        }
        let found = self.tree().and_then(|tree| tree.anchor_at(position));
        self.answers
            .anchors
            .borrow_mut()
            .insert(position, found.clone());
        found
    }
}

impl<M: SyntaxMatcher + 'static> SyntaxMatcher for RememberingMatcher<M> {
    fn parse(&self, file: &str, text: &str) -> Option<Box<dyn SyntaxTree>> {
        let known = self
            .files
            .borrow()
            .get(file)
            .filter(|one| one.text == text)
            .map(Rc::clone);
        let parsed = OnceCell::new();
        let answers = match known {
            Some(answers) => answers,
            None => {
                // A file of an extension with no grammar is no tree, and is asked again.
                let _ = parsed.set(Some(self.inner.parse(file, text)?));
                let answers = Rc::new(Answers {
                    text: text.to_owned(),
                    ..Answers::default()
                });
                self.files
                    .borrow_mut()
                    .insert(file.to_owned(), Rc::clone(&answers));
                answers
            }
        };
        Some(Box::new(Tree {
            file: file.to_owned(),
            answers,
            inner: Rc::clone(&self.inner),
            parsed,
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use goodbones_campaigns::infrastructure::syntax_matcher_live::AstGrepMatcher;
    use goodbones_core::ports::syntax_matcher::{Position, QueryLimits, SyntaxMatcher, SyntaxTree};
    use serde_json::json;

    use super::RememberingMatcher;

    struct Counting(AstGrepMatcher, Rc<Cell<usize>>);

    impl SyntaxMatcher for Counting {
        fn parse(&self, file: &str, text: &str) -> Option<Box<dyn SyntaxTree>> {
            self.1.set(self.1.get() + 1);
            self.0.parse(file, text)
        }
    }

    #[test]
    fn a_text_is_parsed_once_for_every_time_it_is_asked() {
        let parses = Rc::new(Cell::new(0));
        let matcher =
            RememberingMatcher::over(Counting(AstGrepMatcher::typescript(), Rc::clone(&parses)));
        let rule = json!({ "pattern": "fetch($A)" });
        let text = "const load = () => fetch(1);\n";
        for _ in 0..3 {
            let tree = matcher.parse("a.ts", text).unwrap();
            assert_eq!(tree.find_all(&rule).unwrap().len(), 1);
            let at = Position {
                line: 0,
                column: 20,
            };
            assert_eq!(tree.anchor_at(at).as_deref(), Some("load"));
        }
        assert_eq!(parses.get(), 1);

        let tree = matcher.parse("a.ts", text).unwrap();
        let limits = QueryLimits {
            depth: 100,
            bytes: 10_000,
            late: &|| false,
        };
        assert_eq!(tree.find_within(&rule, &limits).unwrap().len(), 1);
        let shared = tree.shared();
        let found = std::thread::spawn(move || shared.find_all(&json!({ "pattern": "fetch($A)" })));
        assert_eq!(found.join().unwrap().unwrap().len(), 1);
        assert_eq!(parses.get(), 2);

        let tree = matcher.parse("a.ts", "fetch(1);\nfetch(2);\n").unwrap();
        assert_eq!(tree.find_all(&rule).unwrap().len(), 2);
        assert_eq!(parses.get(), 3);
        assert!(matcher.parse("a.unknown", text).is_none());
    }
}
