mod common;

use common::start;
use synapse_server::Limits;

#[test]
fn the_root_names_the_service_and_serves_no_page() {
    let base = start(Limits::default());
    let answer = reqwest::blocking::get(format!("{base}/")).unwrap();

    assert_eq!(answer.status().as_u16(), 200);
    assert_eq!(answer.headers()["content-type"], "application/json");

    let body: serde_json::Value = answer.json().unwrap();

    assert_eq!(body["service"], "synapse-server");
}
