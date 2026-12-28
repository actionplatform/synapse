use super::uses::Action;
use crate::translation::shell::{quote, Value};

pub fn settings(action: &Action) -> Vec<String> {
    let line = |(name, value): (&str, &Value)| {
        let name = name.replace(' ', "_").to_uppercase();

        format!("{}{}", quote(&format!("INPUT_{name}=")), value.word())
    };

    let args = action.given.get("args").filter(|_| !action.values.contains_key("args"));

    action.values.iter().map(|(name, value)| (name.as_str(), value)).chain(args.map(|value| ("args", value))).map(line).collect()
}
