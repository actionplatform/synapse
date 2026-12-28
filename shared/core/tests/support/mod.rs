use std::fs;
use std::path::PathBuf;

use synapse_core::translation::json::Json;

pub fn own(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(path)
}

pub fn load(path: PathBuf) -> String {
    fs::read_to_string(&path).unwrap_or_else(|failure| panic!("{}: {failure}", path.display()))
}

pub fn json(path: &str) -> Json {
    Json::parse(&load(own(path))).expect("a JSON fixture")
}

pub fn items(value: &Json) -> &[Json] {
    match value {
        Json::Array(items) => items,
        _ => panic!("not a list"),
    }
}

pub fn field<'a>(value: &'a Json, name: &str) -> Option<&'a Json> {
    match value {
        Json::Object(object) => object.get(name),
        _ => panic!("not an object"),
    }
}
