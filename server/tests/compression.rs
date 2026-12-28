mod common;

use std::io::Write;

use common::{admin, start};
use flate2::write::GzEncoder;
use flate2::Compression;
use reqwest::blocking::Client as Http;
use synapse_server::Limits;

/// Sends and receives bodies as they are on the wire.
fn raw() -> Http {
    Http::builder().no_gzip().build().unwrap()
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::new(4));

    encoder.write_all(bytes).unwrap();

    encoder.finish().unwrap()
}

#[test]
fn large_bodies_travel_compressed_both_ways() {
    let base = start(Limits::default());
    let owner = admin(&base);
    let text = vec![b'a'; 256 << 10];

    owner.cluster().unwrap();

    let sha = owner.put_module(text.clone()).unwrap().sha;

    assert_eq!(owner.get_module(&sha).unwrap(), text);

    let answer = raw()
        .get(format!("{base}/v1/modules/{sha}"))
        .bearer_auth(owner.token())
        .header("accept-encoding", "gzip")
        .send()
        .unwrap();

    assert_eq!(answer.headers()["content-encoding"], "gzip");
    assert_eq!(answer.headers()["accept-encoding"], "gzip");
    assert!(answer.bytes().unwrap().len() < text.len() / 10);

    let plain = raw().get(format!("{base}/v1/modules/{sha}")).bearer_auth(owner.token()).send().unwrap();

    assert!(plain.headers().get("content-encoding").is_none());
    assert_eq!(plain.bytes().unwrap().len(), text.len());
}

#[test]
fn a_compressed_body_cannot_expand_past_the_limit() {
    let base = start(Limits {
        upload_bytes: 64 << 10,
        ..Limits::default()
    });
    let owner = admin(&base);
    let put = |body: Vec<u8>| {
        raw()
            .put(format!("{base}/v1/modules"))
            .bearer_auth(owner.token())
            .header("content-encoding", "gzip")
            .body(body)
            .send()
            .unwrap()
            .status()
            .as_u16()
    };

    assert_eq!(put(gzip(&[0; 1 << 20])), 413);
    assert_eq!(put(b"not gzip".to_vec()), 400);
    assert_eq!(put(gzip(b"small")), 200);
}
