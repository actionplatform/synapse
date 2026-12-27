use std::rc::Rc;

use super::syntax::{argument, calls, minutes, named};
use super::translator::Translator;
use super::types::{Context, Sections};
use super::values::constant;
use crate::translation::groovy::{literal, Call, Expression};
use crate::translation::json::{parse_number, Json};
use crate::translation::plan::{Kind, Parameter};
use crate::translation::unsupported::Result;

pub fn read_settings(translator: &mut Translator, sections: &Sections, context: &Context) -> Result<()> {
    for item in inside(sections, "options") {
        match item.name.as_str() {
            "skipDefaultCheckout" => translator.checkout = !item.args.is_empty() && literal(item.first())? == "false",
            "timeout" => {
                let unit = literal(named(&item.args, "unit"))?;
                let time = parse_number(&literal(argument(&item.args, "time"))?);

                translator.minutes = time * minutes(&unit).unwrap_or(1.0);
            }
            name => translator.notes.change(format!("The option \"{name}\" has no effect")),
        }
    }

    if sections.contains_key("triggers") {
        translator.notes.change("\"triggers\" has no effect: the pipeline runs when you press the button");
    }

    if sections.contains_key("libraries") {
        translator.notes.change("Shared libraries are not loaded");
    }

    for item in inside(sections, "parameters") {
        read_parameter(translator, item, context)?;
    }

    Ok(())
}

fn inside<'a>(sections: &'a Sections, name: &str) -> impl Iterator<Item = &'a Rc<Call>> {
    calls(sections.get(name).map_or(&[], |section| section.statements()))
}

fn read_parameter(translator: &mut Translator, item: &Call, context: &Context) -> Result<()> {
    let get = |name: &str| named(&item.args, name);
    let name = literal(get("name"))?;
    let options = choices(get("choices"))?;

    let kind = match item.name.as_str() {
        "booleanParam" => Kind::Boolean,
        "choice" => Kind::Choice,
        _ => Kind::String,
    };

    if !["booleanParam", "choice", "string", "text"].contains(&item.name.as_str()) {
        let shown = if name.is_empty() { &item.name } else { &name };

        translator
            .notes
            .gap(format!("The parameter \"{shown}\": the type \"{}\" is not supported, its value is empty", item.name));
    }

    let description = constant(translator, get("description"), context, "the description")?;

    let value = match get("defaultValue") {
        Some(value) => constant(translator, Some(value), context, "the default")?,
        None if kind == Kind::Boolean => "false".into(),
        None => options.first().cloned().unwrap_or_default(),
    };

    let chosen = translator.options.inputs.get(&name).unwrap_or(&value);
    let chosen: Json = if kind == Kind::Boolean { (chosen == "true").into() } else { chosen.as_str().into() };

    translator.params.insert(name.clone(), chosen);
    translator.parameters.push(Parameter {
        name,
        description,
        kind,
        options,
        value,
        required: false,
    });

    Ok(())
}

fn choices(value: Option<&Rc<Expression>>) -> Result<Vec<String>> {
    if let Some(Expression::List(items)) = value.map(AsRef::as_ref) {
        return items.iter().map(|item| literal(Some(&item.value))).collect();
    }

    Ok(literal(value)?.split('\n').filter(|item| !item.is_empty()).map(String::from).collect())
}
