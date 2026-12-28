use axum::extract::{DefaultBodyLimit, MatchedPath, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use axum::{middleware, Json, Router};
use synapse_core::journal;
use tower_http::compression::{CompressionLayer, CompressionLevel};

use crate::{
    account, applications, auth, files, grpc, installs, jobs, leases, logs, metrics, nodes, ready, tasks, translation, worker,
    workflows, App,
};

pub const RESET_HERE: &str = "/v1/password/local";
/// The routes of who has no token yet.
pub const OPEN: [&str; 5] = ["/v1/sessions", "/v1/sessions/claim", "/v1/password/forgot", "/v1/password/reset", RESET_HERE];

pub fn router(shared: App) -> Router {
    let open = Router::new()
        .route("/v1/sessions", post(account::sign_in))
        .route("/v1/sessions/claim", post(account::claim))
        .route("/v1/password/forgot", post(account::forgot))
        .route("/v1/password/reset", post(account::reset))
        .route(RESET_HERE, post(account::reset_here))
        .layer(middleware::from_fn_with_state(shared.clone(), auth::open));

    Router::new()
        .route("/v1/cluster", post(account::create).get(nodes::cluster))
        .route("/v1/sessions/end", post(account::sign_out))
        .route("/v1/sessions/share", post(account::share))
        .route("/v1/password", post(account::change))
        .route("/v1/applications", post(applications::create).get(applications::list))
        .route("/v1/applications/{name}/rules", post(applications::set_rules))
        .route("/v1/applications/{name}/revoke", post(applications::revoke))
        .route("/v1/agents/register", post(nodes::register))
        .route("/v1/agents/usage", post(nodes::report))
        .route("/v1/agents/pause", post(nodes::pause))
        .route("/v1/agents/labels", post(nodes::relabel))
        .route("/v1/agents/install", post(installs::report))
        .route("/v1/nodes/{key}/install", post(installs::request))
        .route("/v1/agents/leave", post(nodes::leave))
        .route("/v1/nodes", get(nodes::nodes))
        .route("/v1/nodes/{key}/revoke", post(nodes::revoke))
        .route("/v1/nodes/{key}/drain", post(nodes::drain))
        .route("/v1/nodes/{key}/resume", post(nodes::resume))
        .route("/v1/nodes/{key}/limits", put(nodes::limit))
        .route("/v1/modules", put(tasks::put_module))
        .route("/v1/modules/{sha}", get(tasks::get_module))
        .route("/v1/files", put(files::put_files))
        .route("/v1/files/missing", post(files::missing))
        .route("/v1/projects", put(files::put_project))
        .route("/v1/projects/{sha}/files", post(files::read_files))
        .route("/v1/tasks", post(tasks::create_task))
        .route("/v1/tasks/next", get(leases::next_task))
        .route("/v1/tasks/{id}", get(tasks::task_detail))
        .route("/v1/tasks/{id}/inputs/{name}", put(tasks::put_input).get(tasks::get_input))
        .route("/v1/tasks/{id}/ready", post(tasks::ready))
        .route("/v1/tasks/{id}/release", post(tasks::release))
        .route("/v1/tasks/{id}/heartbeat", post(leases::heartbeat))
        .route("/v1/tasks/{id}/outputs/{name}", put(leases::put_output).get(tasks::get_output))
        .route("/v1/tasks/{id}/log", post(logs::append_log).get(logs::get_log))
        .route("/v1/tasks/{id}/complete", post(leases::complete))
        .route("/v1/workflows", post(workflows::create).get(workflows::list))
        .route("/v1/workflows/translate", post(translation::create))
        .route("/v1/workflows/{id}", get(workflows::read))
        .route("/v1/workflows/{id}/cancel", post(workflows::cancel))
        .route("/v1/workflows/{id}/files", delete(workflows::free))
        .route("/v1/jobs", get(jobs::jobs).post(tasks::create_job))
        .route("/v1/jobs/{id}", get(jobs::job))
        .route("/v1/jobs/{id}/cancel", post(jobs::cancel))
        .route("/v1/jobs/{id}/files", delete(jobs::free))
        .route("/v1/history", get(jobs::history_jobs))
        .route("/v1/history/{job}", get(jobs::history_job))
        .route("/v1/history/{job}/tasks", get(jobs::history_tasks))
        .route("/v1/history/{job}/tasks/{task}", get(jobs::history_task))
        .route("/v1/history/{job}/tasks/{task}/log", get(logs::history_log))
        .layer(DefaultBodyLimit::disable())
        .layer(middleware::from_fn_with_state(shared.clone(), auth::auth))
        .merge(open)
        .merge(grpc::router(shared.clone()))
        .merge(pages())
        .route("/ready", get(ready::read))
        .route("/metrics", get(metrics::read))
        .route_layer(middleware::from_fn_with_state(shared.clone(), observe))
        .layer(middleware::from_fn(track))
        .layer(compressed())
        .with_state(shared)
}

/// What a server answers without looking at any cluster.
pub fn pages<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new().route("/", get(service)).route("/join", get(worker::page)).route("/worker/{*path}", get(worker::file))
}

pub fn compressed() -> CompressionLayer {
    CompressionLayer::new().quality(CompressionLevel::Precise(4))
}

async fn track(request: Request, next: Next) -> Response {
    journal::scoped(next.run(request)).await
}

async fn observe(State(app): State<App>, request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let path = request.extensions().get::<MatchedPath>().cloned();
    let route = path.as_ref().map_or("other", MatchedPath::as_str);
    let timing = synapse_telemetry::timed(method.as_str(), route);

    let response = next.run(request).await;
    let status = response.status();

    app.metrics.answered(status);

    if status.is_server_error() {
        tracing::warn!("{status} from {method} {route}");
    }

    if status == StatusCode::INTERNAL_SERVER_ERROR {
        synapse_telemetry::broken_request(method.as_str(), route, status.as_u16());
    }

    if let Some(finish) = timing {
        finish();
    }

    response
}

async fn service() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "service": "synapse-server", "version": env!("CARGO_PKG_VERSION") }))
}
