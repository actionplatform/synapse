use std::rc::Rc;

use indexmap::IndexSet;

use super::syntax::calls;
use super::translator::Translator;
use super::types::Context;
use super::values::resolve;
use crate::translation::groovy::{Call, Statement};
use crate::translation::shell::{size_of, Values};
use crate::translation::unsupported::{Failure, Result};

pub fn read_environment(translator: &mut Translator, section: Option<&Rc<Call>>, context: &Context) -> Result<Values> {
    translator.budget.spend(size_of(&context.local.borrow()))?;

    let mut found = Values::new();
    let inner = context.with(Values::new());

    for item in section.map_or(&[][..], |section| section.statements()) {
        let Statement::Assign { name, value, .. } = item else {
            return Err(Failure::at("only NAME = value is allowed in an environment", item.line()));
        };

        let value = match resolve(translator, value, &inner) {
            Ok(value) => value,
            Err(failure) => {
                translator.gap(&format!("{}, variable \"{name}\"", context.place), failure)?;

                "".into()
            }
        };

        inner.local.borrow_mut().insert(name.clone(), value.clone());
        found.insert(name.clone(), value);
    }

    Ok(found)
}

pub fn note_tools(translator: &Translator, section: Option<&Rc<Call>>, place: &str) {
    let block = section.map_or(&[][..], |section| section.statements());
    let names: IndexSet<&str> = calls(block).map(|item| item.name.as_str()).collect();

    if !names.is_empty() {
        let names: Vec<&str> = names.into_iter().collect();

        translator
            .notes
            .change(format!("{place}: the node must have {} installed, \"tools\" installs nothing", names.join(", ")));
    }
}
