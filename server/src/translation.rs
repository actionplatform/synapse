use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::rejection::JsonRejection;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use synapse_core::limits::Denied;
use synapse_core::translation::{translate, Files, Options};
use synapse_protocol::translation::{NewTranslation, TranslationInfo};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::auth::Caller;
use crate::App;

const AT_ONCE: usize = 8;
const EACH_CLUSTER: usize = 2;
const WAIT: Duration = Duration::from_secs(20);
const READ_TIME: Duration = Duration::from_secs(20);

const BUSY: Denied = (StatusCode::SERVICE_UNAVAILABLE, "too many translations, try again");
const BROKEN: Denied = (StatusCode::INTERNAL_SERVER_ERROR, "the translation failed");

static FILES: LazyLock<Files> = LazyLock::new(Files::github);

type Permits = (OwnedSemaphorePermit, OwnedSemaphorePermit);

/// Keeps translations from taking the server: a few at once, and fewer for each cluster.
pub struct Translations {
    all: Arc<Semaphore>,
    clusters: Mutex<HashMap<String, Arc<Semaphore>>>,
}

impl Default for Translations {
    fn default() -> Self {
        Self {
            all: Arc::new(Semaphore::new(AT_ONCE)),
            clusters: Mutex::default(),
        }
    }
}

impl Translations {
    fn cluster(&self, id: &str) -> Arc<Semaphore> {
        let mut clusters = self.clusters.lock().unwrap_or_else(PoisonError::into_inner);

        clusters.retain(|_, permits| Arc::strong_count(permits) > 1);

        clusters.entry(id.to_string()).or_insert_with(|| Arc::new(Semaphore::new(EACH_CLUSTER))).clone()
    }

    async fn admit(&self, cluster: &str) -> Result<Permits, Denied> {
        let own = self.cluster(cluster);

        let admitted = async {
            let own = own.acquire_owned().await.map_err(|_| BUSY)?;
            let any = self.all.clone().acquire_owned().await.map_err(|_| BUSY)?;

            Ok((own, any))
        };

        tokio::time::timeout(WAIT, admitted).await.unwrap_or(Err(BUSY))
    }
}

pub async fn create(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Result<Json<NewTranslation>, JsonRejection>,
) -> Response {
    let Json(request) = match body {
        Ok(request) => request,
        Err(rejection) => return (StatusCode::UNPROCESSABLE_ENTITY, rejection.body_text()).into_response(),
    };

    let permits = match app.translations.admit(&caller.cluster).await {
        Ok(permits) => permits,
        Err(denied) => return denied.into_response(),
    };

    let translated = tokio::task::spawn_blocking(move || {
        let _permits = permits;

        read(request)
    });

    match translated.await {
        Ok(translation) => Json(translation).into_response(),
        Err(_) => BROKEN.into_response(),
    }
}

fn read(request: NewTranslation) -> TranslationInfo {
    let until = Instant::now() + READ_TIME;

    let options = Options {
        repository: request.repository,
        reference: request.reference,
        inputs: request.inputs.into_iter().collect(),
        read: &|repository, reference, path| FILES.read(repository, reference, path, until),
    };

    translate(&request.text, &options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn one_cluster_leaves_room_for_the_others() {
        let translations = Translations::default();
        let first = translations.admit("a").await.unwrap();
        let _second = translations.admit("a").await.unwrap();

        assert!(translations.admit("a").await.is_err());
        assert!(translations.admit("b").await.is_ok());

        drop(first);

        assert!(translations.admit("a").await.is_ok());
        assert_eq!(translations.cluster("c").available_permits(), EACH_CLUSTER);
        assert_eq!(translations.clusters.lock().unwrap().len(), 2);
    }
}
