mod common;

use common::{admin, agent, start, status, BEAT};
use reqwest::blocking::Client as Http;
use synapse_server::Limits;

const DASHBOARD: &str = "9.9.9.9";

fn ask(base: &str, forwarded: Option<&str>, visitor: Option<&str>) -> u16 {
    let mut request = Http::new().get(format!("{base}/v1/cluster")).bearer_auth(admin(base).token());

    if let Some(address) = forwarded {
        request = request.header("x-forwarded-for", address);
    }

    if let Some(address) = visitor {
        request = request.header("x-synapse-visitor", address);
    }

    request.send().unwrap().status().as_u16()
}

fn guess(base: &str, forwarded: Option<&str>) -> u16 {
    let mut request = Http::new().get(format!("{base}/v1/cluster")).bearer_auth("guess");

    if let Some(address) = forwarded {
        request = request.header("x-forwarded-for", address);
    }

    request.send().unwrap().status().as_u16()
}

fn limited() -> Limits {
    Limits {
        address_requests: 3,
        dashboards: vec![DASHBOARD.parse().unwrap()],
        ..Limits::default()
    }
}

#[test]
fn an_address_is_limited_whatever_token_it_uses() {
    let base = start(limited());

    for _ in 0..3 {
        assert_eq!(ask(&base, Some("8.8.8.8"), None), 200);
    }

    assert_eq!(ask(&base, Some("8.8.8.8"), None), 503);
    assert_eq!(ask(&base, Some("8.8.8.8"), Some("1.1.1.1")), 503);
    assert_eq!(ask(&base, Some("1.1.1.1"), None), 200);
}

#[test]
fn visitors_of_a_dashboard_are_limited_apart() {
    for dashboard in [None, Some("172.18.0.4"), Some(DASHBOARD)] {
        let base = start(limited());

        for _ in 0..3 {
            assert_eq!(ask(&base, dashboard, Some("8.8.8.8")), 200, "{dashboard:?}");
        }

        assert_eq!(ask(&base, dashboard, Some("8.8.8.8")), 503, "{dashboard:?}");
        assert_eq!(ask(&base, dashboard, Some("1.1.1.1")), 200, "{dashboard:?}");
        assert_eq!(ask(&base, Some("8.8.8.8"), None), 503, "{dashboard:?}");
    }
}

#[test]
fn a_bad_token_counts_for_its_address() {
    let base = start(limited());

    assert_eq!([0; 4].map(|_| guess(&base, Some("8.8.8.8"))), [401, 401, 401, 503]);
}

#[test]
fn a_client_without_a_public_address_is_limited_too() {
    let base = start(limited());
    let answers: Vec<u16> = (0..40).map(|_| guess(&base, None)).collect();

    assert_eq!((answers[0], answers[39]), (401, 503));
    assert_eq!(guess(&base, Some("8.8.8.8")), 401);
}

#[test]
fn nodes_keep_polling_when_the_admin_is_refused() {
    let base = start(Limits {
        cluster_requests: 20,
        ..Limits::default()
    });
    let owner = admin(&base);
    let (worker, id) = agent(&base, &owner);

    let ask = || Http::new().get(format!("{base}/v1/nodes")).bearer_auth(owner.token()).send().unwrap().status().as_u16();

    assert!((0..40).any(|_| ask() == 503));

    for _ in 0..5 {
        assert_eq!(status(worker.heartbeat(1, &id, 1, BEAT)), 404);
    }
}
