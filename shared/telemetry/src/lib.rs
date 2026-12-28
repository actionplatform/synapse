//! Error reports, and timing of a server, sent to Sentry. Nothing is sent without a DSN, and no report has a
//! message or anything that came from a user.

mod logs;
mod transport;

use std::borrow::Cow;
use std::error::Error;
use std::io;
use std::panic;
use std::path::Path;
use std::sync::{Arc, Once};
use std::time::Duration;

use sentry::protocol::{Event, Exception, Frame, Stacktrace};
use sentry::types::Dsn;
use sentry::{ClientInitGuard, ClientOptions, Level, TransactionContext};

pub use logs::log;
pub use transport::dropped;

use transport::Sender;

const TRACES: f32 = 0.1;
/// The part of the requests that is timed where the time is most of a waiting node, or the request is small and frequent.
const FREQUENT: f32 = 0.001;
const FREQUENT_ROUTES: [&str; 6] = [
    "/v1/tasks/next",
    "/v1/tasks/{id}/heartbeat",
    "/v1/tasks/{id}/log",
    "/v1/agents/usage",
    "/v1/history/{job}/tasks/{task}/log",
    "/synapse.v1.Agent/{method}",
];
/// The part of the requests that is timed where files move or the server does heavy work.
const HEAVY: f32 = 0.5;
const HEAVY_ROUTES: [&str; 7] = [
    "/v1/modules",
    "/v1/files",
    "/v1/projects",
    "/v1/tasks/{id}/inputs/{name}",
    "/v1/tasks/{id}/outputs/{name}",
    "/v1/tasks/{id}/complete",
    "/v1/workflows/translate",
];
/// The routes that answer when something happens, whose time is a wait and not work.
const WAITING_ROUTES: [&str; 2] = ["/v1/tasks/next", "/v1/history/{job}/tasks/{task}/log"];
const FLUSH: Duration = Duration::from_secs(2);

/// Keep it until the program ends: dropping it sends what is left.
pub type Guard = ClientInitGuard;

/// For a server, whose operator names the Sentry project. It also sends the timing of a part of the requests.
pub fn server(dsn: Option<String>, version: &str) -> Option<Guard> {
    start(dsn.as_deref()?, format!("synapse-server@{version}"), sampled)
}

/// For a program on the machine of a user. `dsn` is set only when an official release is built, and
/// `SYNAPSE_TELEMETRY=0` turns the reports off.
pub fn client(dsn: Option<&str>, app: &str, version: &str) -> Option<Guard> {
    if !allowed(std::env::var("SYNAPSE_TELEMETRY").ok().as_deref()) {
        return None;
    }

    start(dsn?, format!("{app}@{version}"), |_| 0.0)
}

fn allowed(setting: Option<&str>) -> bool {
    !matches!(setting.map(|value| value.trim().to_ascii_lowercase()).as_deref(), Some("0" | "false" | "off" | "no"))
}

/// The part of the requests to a route that is timed. The name of a transaction is its method and its route.
fn sampled(transaction: &str) -> f32 {
    let route = transaction.split_once(' ').map_or(transaction, |(_, route)| route);

    if FREQUENT_ROUTES.contains(&route) {
        return FREQUENT;
    }

    if HEAVY_ROUTES.contains(&route) {
        return HEAVY;
    }

    TRACES
}

fn options(dsn: Dsn, release: String, traces: fn(&str) -> f32) -> ClientOptions {
    let mut options = ClientOptions::new()
        .release(release)
        .server_name("synapse")
        .default_integrations(false)
        .send_default_pii(false)
        .max_breadcrumbs(0)
        .traces_sampler(move |transaction| traces(transaction.name()))
        .before_send(|event| Some(scrub(event)));

    options.dsn = Some(dsn);
    options.auto_session_tracking = false;

    options
}

fn start(dsn: &str, release: String, traces: fn(&str) -> f32) -> Option<Guard> {
    let dsn = dsn.trim().parse::<Dsn>().ok()?;
    let sender = Arc::new(Sender::new(&dsn));
    let guard = sentry::init(options(dsn, release, traces).transport(sender));

    report_panics();

    Some(guard)
}

fn report_panics() {
    static HOOK: Once = Once::new();

    HOOK.call_once(|| {
        let previous = panic::take_hook();

        panic::set_hook(Box::new(move |info| {
            let place = info.location().map(|location| format!("at {}:{}", file_name(location.file()), location.line()));

            capture("panic", place, Level::Fatal, &[]);

            if let Some(client) = sentry::Hub::current().client() {
                client.flush(Some(FLUSH));
            }

            previous(info);
        }));
    });
}

/// Reports that a part of the program stopped. Only the kind of a system error goes with it, never its message.
pub fn failed(part: &str, error: &(dyn Error + 'static)) {
    capture("stopped", Some(describe(part, error)), Level::Error, &[]);
}

/// Reports a request that the server could not answer. `route` is the pattern, such as `/v1/jobs/{id}`.
pub fn broken_request(method: &str, route: &str, status: u16) {
    capture("request", Some(format!("{status} from {method} {route}")), Level::Error, &[method, route, &status.to_string()]);
}

/// Times one request until the answer is called. There is nothing to call without a server project.
pub fn timed(method: &str, route: &str) -> Option<impl FnOnce()> {
    sentry::Hub::current().client()?;

    let kind = if WAITING_ROUTES.contains(&route) { "http.server.wait" } else { "http.server" };
    let transaction = sentry::start_transaction(TransactionContext::new(&format!("{method} {route}"), kind));

    Some(move || transaction.finish())
}

fn describe(part: &str, error: &(dyn Error + 'static)) -> String {
    let mut cause = Some(error);

    while let Some(error) = cause {
        if let Some(error) = error.downcast_ref::<io::Error>() {
            return format!("{part}: {:?}", error.kind());
        }

        cause = error.source();
    }

    part.to_string()
}

/// Sends a report. Those with the same `group` count as one problem, and an empty one leaves the choice to Sentry.
fn capture(kind: &str, value: Option<String>, level: Level, group: &[&str]) {
    let exception = Exception {
        ty: kind.to_string(),
        value,
        stacktrace: sentry::integrations::backtrace::current_stacktrace(),
        ..Default::default()
    };

    let mut event = Event {
        level,
        exception: vec![exception].into(),
        ..Default::default()
    };

    if !group.is_empty() {
        event.fingerprint = group.iter().map(|part| Cow::from(part.to_string())).collect();
    }

    sentry::capture_event(event);
}

/// Builds the report again from what may be sent, whatever else was added to it.
fn scrub(event: Event<'static>) -> Event<'static> {
    let exception: Vec<Exception> = event
        .exception
        .values
        .into_iter()
        .map(|exception| Exception {
            ty: exception.ty,
            value: exception.value,
            stacktrace: exception.stacktrace.map(|stacktrace| Stacktrace {
                frames: stacktrace.frames.into_iter().map(frame).collect(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .collect();

    let tags = [("os", std::env::consts::OS), ("arch", std::env::consts::ARCH)];

    Event {
        event_id: event.event_id,
        level: event.level,
        fingerprint: event.fingerprint,
        timestamp: event.timestamp,
        platform: event.platform,
        release: event.release,
        environment: event.environment,
        server_name: event.server_name,
        sdk: event.sdk,
        exception: exception.into(),
        tags: tags.map(|(key, value)| (key.to_string(), value.to_string())).into(),
        ..Default::default()
    }
}

fn frame(frame: Frame) -> Frame {
    Frame {
        function: frame.function,
        filename: frame.filename.map(|name| file_name(&name)),
        lineno: frame.lineno,
        in_app: frame.in_app,
        ..Default::default()
    }
}

/// The paths of the machine that built the program may name a person.
fn file_name(path: &str) -> String {
    let path = Path::new(path);

    if path.is_relative() {
        return path.display().to_string();
    }

    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "/home/someone/syn_key_secret";

    fn captured(run: impl FnOnce()) -> Vec<Event<'static>> {
        let dsn = "https://public@example.invalid/1".parse().expect("a test DSN");

        sentry::test::with_captured_events_options(run, options(dsn, "test".into(), |_| 0.0))
    }

    #[test]
    fn a_report_has_no_message_and_no_data_of_a_user() {
        let events = captured(|| {
            sentry::configure_scope(|scope| {
                scope.set_extra("command", SECRET.into());
                scope.set_user(Some(sentry::User {
                    email: Some(SECRET.into()),
                    ..Default::default()
                }));
            });

            failed("agent", &io::Error::new(io::ErrorKind::PermissionDenied, SECRET));
        });

        let sent = format!("{events:?}");

        assert_eq!(events.len(), 1);
        assert!(sent.contains("agent: PermissionDenied"));
        assert!(!sent.contains("someone"));
        assert!(!sent.contains("syn_key"));
    }

    #[test]
    fn broken_requests_are_grouped_by_their_route() {
        let events = captured(|| {
            broken_request("GET", "/v1/jobs/{id}", 500);
            broken_request("GET", "/v1/jobs", 500);
        });

        assert_eq!(*events[0].fingerprint, ["GET", "/v1/jobs/{id}", "500"]);
        assert_eq!(*events[1].fingerprint, ["GET", "/v1/jobs", "500"]);
    }

    #[test]
    fn requests_are_sampled_by_their_route() {
        assert!(sampled("GET /v1/tasks/next") < sampled("GET /v1/nodes"));
        assert!(sampled("PUT /v1/modules") > sampled("GET /v1/nodes"));
        assert!(timed("GET", "/v1/nodes").is_none());
    }

    #[test]
    fn telemetry_can_be_turned_off() {
        assert!(allowed(None));
        assert!(allowed(Some("1")));
        assert!(!allowed(Some("0")));
        assert!(!allowed(Some(" Off ")));
    }
}
