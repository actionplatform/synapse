//! Error reports, and timing of a server, sent to Sentry. Nothing is sent without a DSN, and no report has a
//! message or anything that came from a user.

mod transport;

use std::error::Error;
use std::io;
use std::panic;
use std::path::Path;
use std::sync::{Arc, Once};
use std::time::Duration;

use sentry::protocol::{Event, Exception, Frame, Stacktrace};
use sentry::types::Dsn;
use sentry::{ClientInitGuard, ClientOptions, Level, TransactionContext};

use transport::Sender;

const SERVER_TRACES: f32 = 0.1;
const FLUSH: Duration = Duration::from_secs(2);

/// Keep it until the program ends: dropping it sends what is left.
pub type Guard = ClientInitGuard;

/// For a server, whose operator names the Sentry project. It also sends the timing of 1 request in 10.
pub fn server(dsn: Option<String>, version: &str) -> Option<Guard> {
    start(dsn.as_deref()?, format!("synapse-server@{version}"), SERVER_TRACES)
}

/// For a program on the machine of a user. `dsn` is set only when an official release is built, and
/// `SYNAPSE_TELEMETRY=0` turns the reports off.
pub fn client(dsn: Option<&str>, app: &str, version: &str) -> Option<Guard> {
    if !allowed(std::env::var("SYNAPSE_TELEMETRY").ok().as_deref()) {
        return None;
    }

    start(dsn?, format!("{app}@{version}"), 0.0)
}

fn allowed(setting: Option<&str>) -> bool {
    !matches!(setting.map(|value| value.trim().to_ascii_lowercase()).as_deref(), Some("0" | "false" | "off" | "no"))
}

fn options(dsn: Dsn, release: String, traces: f32) -> ClientOptions {
    let mut options = ClientOptions::new()
        .release(release)
        .server_name("synapse")
        .default_integrations(false)
        .send_default_pii(false)
        .max_breadcrumbs(0)
        .traces_sample_rate(traces)
        .before_send(|event| Some(scrub(event)));

    options.dsn = Some(dsn);
    options.auto_session_tracking = false;

    options
}

fn start(dsn: &str, release: String, traces: f32) -> Option<Guard> {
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

            capture("panic", place, Level::Fatal);

            if let Some(client) = sentry::Hub::current().client() {
                client.flush(Some(FLUSH));
            }

            previous(info);
        }));
    });
}

/// Reports that a part of the program stopped. Only the kind of a system error goes with it, never its message.
pub fn failed(part: &str, error: &(dyn Error + 'static)) {
    capture("stopped", Some(describe(part, error)), Level::Error);
}

/// Reports a request that the server could not answer. `route` is the pattern, such as `/v1/jobs/{id}`.
pub fn broken_request(method: &str, route: &str, status: u16) {
    capture("request", Some(format!("{status} from {method} {route}")), Level::Error);
}

/// Times one request. Without a server project, or when it is not sampled, nothing is sent.
pub fn timed(method: &str, route: &str) -> impl FnOnce() {
    let context = TransactionContext::new(&format!("{method} {route}"), "http.server");
    let transaction = sentry::start_transaction(context);

    move || transaction.finish()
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

fn capture(kind: &str, value: Option<String>, level: Level) {
    let exception = Exception {
        ty: kind.to_string(),
        value,
        stacktrace: sentry::integrations::backtrace::current_stacktrace(),
        ..Default::default()
    };

    sentry::capture_event(Event {
        level,
        exception: vec![exception].into(),
        ..Default::default()
    });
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

        sentry::test::with_captured_events_options(run, options(dsn, "test".into(), 0.0))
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
    fn telemetry_can_be_turned_off() {
        assert!(allowed(None));
        assert!(allowed(Some("1")));
        assert!(!allowed(Some("0")));
        assert!(!allowed(Some(" Off ")));
    }
}
