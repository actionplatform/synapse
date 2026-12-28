use axum::http::request::Parts;
use axum::http::{Method, StatusCode};
use synapse_core::limits::Denied;
use synapse_core::state::Cluster;

use super::segments;

const CLOSED: Denied = (StatusCode::FORBIDDEN, "the key of an application only sends and reads its own work");
const NOT_FOUND: Denied = (StatusCode::NOT_FOUND, "the application sent no such work");

/// Lets an application send work and read its own, and nothing else.
pub(super) fn check(cluster: Option<&Cluster>, name: &str, parts: &Parts) -> Result<(), Denied> {
    let path = segments(parts.uri.path());
    let owns = |test: &dyn Fn(&Cluster) -> bool| cluster.is_some_and(test).then_some(()).ok_or(NOT_FOUND);
    let task = |id: &str| owns(&|cluster| id.parse().is_ok_and(|id| cluster.owns_task(name, id)));

    match (&parts.method, path.as_slice()) {
        (&Method::GET, ["v1", "cluster" | "nodes" | "jobs" | "history" | "workflows"])
        | (
            &Method::POST,
            ["v1", "tasks" | "jobs" | "workflows"] | ["v1", "files", "missing"] | ["v1", "workflows", "translate"],
        )
        | (&Method::PUT, ["v1", "modules" | "files" | "projects"])
        | (&Method::HEAD, ["v1", "modules", _]) => Ok(()),
        (&Method::GET, ["v1", "tasks", id] | ["v1", "tasks", id, "inputs" | "outputs", _] | ["v1", "tasks", id, "log"])
        | (&Method::PUT, ["v1", "tasks", id, "inputs", _])
        | (&Method::POST, ["v1", "tasks", id, "ready" | "release"]) => task(id),
        (&Method::GET, ["v1", "jobs", id] | ["v1", "history", id, ..])
        | (&Method::POST, ["v1", "jobs", id, "cancel"])
        | (&Method::DELETE, ["v1", "jobs", id, "files"]) => owns(&|cluster| cluster.owns_job(name, id)),
        (&Method::GET, ["v1", "workflows", id])
        | (&Method::POST, ["v1", "workflows", id, "cancel"])
        | (&Method::DELETE, ["v1", "workflows", id, "files"]) => owns(&|cluster| cluster.owns_workflow(name, id)),
        _ => Err(CLOSED),
    }
}
