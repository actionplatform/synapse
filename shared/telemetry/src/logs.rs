use std::io;

use tracing::level_filters::LevelFilter;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::fmt::writer::MakeWriterExt;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::Layer;

const LEVEL: &str = "SYNAPSE_LOG";
const FORMAT: &str = "SYNAPSE_LOG_FORMAT";

fn filter(level: Option<&str>) -> Targets {
    let level = level.and_then(|level| level.trim().parse().ok()).unwrap_or(LevelFilter::INFO);

    Targets::new().with_default(level.min(LevelFilter::WARN)).with_target("synapse", level)
}

/// Prints what the program does, each line with its time and level: warnings and errors on the standard error and the rest on
/// the standard output. `SYNAPSE_LOG` names the lowest level and `SYNAPSE_LOG_FORMAT=json` gives one object for each line.
pub fn log() {
    let setting = |name| std::env::var(name).ok();
    let writer = io::stderr.with_max_level(tracing::Level::WARN).or_else(io::stdout);
    let lines = tracing_subscriber::fmt::layer().with_writer(writer).with_ansi(false).with_target(false);

    let lines = match setting(FORMAT).as_deref() {
        Some("json") => lines.json().boxed(),
        _ => lines.boxed(),
    };

    let _ = tracing_subscriber::registry().with(lines.with_filter(filter(setting(LEVEL).as_deref()))).try_init();
}

#[cfg(test)]
mod tests {
    use tracing::Level;

    use super::*;

    #[test]
    fn a_level_applies_to_this_program_and_libraries_only_warn() {
        let shown = |level: Option<&str>, target: &str, at: Level| filter(level).would_enable(target, &at);

        assert!(shown(None, "synapse_server", Level::INFO));
        assert!(shown(Some("nonsense"), "synapse_agent::server", Level::INFO));
        assert!(!shown(None, "synapse_server", Level::DEBUG));
        assert!(shown(Some("debug"), "synapse_server", Level::DEBUG));
        assert!(!shown(Some("debug"), "hyper", Level::INFO));
        assert!(shown(None, "hyper", Level::WARN));
        assert!(!shown(Some("error"), "hyper", Level::WARN));
        assert!(!shown(Some("off"), "synapse_server", Level::ERROR));
    }
}
