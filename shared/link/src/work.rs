use std::collections::HashMap;
use std::hash::Hash;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use anyhow::{anyhow, bail, Result};
use synapse_protocol::{rejected, Assignment, Rejected};
use tokio::sync::{mpsc, oneshot, Mutex as Ordered};
use tonic::Streaming;

use crate::client::{accepted, failed, received, Caller, STREAM_LIFE};
use crate::wire::{work_reply, work_request, Answer, Attempt, Frame, Hello, Lease, Offer, Take, WorkReply, WorkRequest};
use crate::Signer;

const FRAMES_AHEAD: usize = 64;

type Place = (u64, u64);
type Waiting<K, T> = Arc<Mutex<Option<HashMap<K, oneshot::Sender<Result<T>>>>>>;

pub(crate) fn lock<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The running attempts and whom to tell when the server takes one back.
#[derive(Clone, Default)]
pub struct Watched(Arc<Mutex<HashMap<Place, Arc<AtomicBool>>>>);

impl Watched {
    pub fn add(&self, place: Place, lost: Arc<AtomicBool>) -> Watch {
        lock(&self.0).insert(place, lost);

        Watch {
            watched: self.clone(),
            place,
        }
    }

    fn running(&self) -> Vec<Attempt> {
        lock(&self.0)
            .keys()
            .map(|(task_id, attempt_id)| Attempt {
                task_id: *task_id,
                attempt_id: *attempt_id,
            })
            .collect()
    }

    fn lose(&self, place: Place) {
        if let Some(lost) = lock(&self.0).get(&place) {
            lost.store(true, Ordering::Relaxed);
        }
    }
}

/// Watches one attempt until it is dropped.
pub struct Watch {
    watched: Watched,
    place: Place,
}

impl Drop for Watch {
    fn drop(&mut self) {
        lock(&self.watched.0).remove(&self.place);
    }
}

fn wait_for<K: Eq + Hash, T>(waiting: &Waiting<K, T>, key: K) -> Result<oneshot::Receiver<Result<T>>> {
    let (send, receive) = oneshot::channel();

    match lock(waiting).as_mut() {
        Some(waiting) => waiting.insert(key, send),
        None => bail!("the stream of work ended"),
    };

    Ok(receive)
}

fn answer<K: Eq + Hash, T>(waiting: &Waiting<K, T>, key: &K, result: Result<T>) {
    if let Some(waiter) = lock(waiting).as_mut().and_then(|waiting| waiting.remove(key)) {
        let _ = waiter.send(result);
    }
}

/// Ends every wait, with the refusal of the server when it gave one.
fn end<K, T>(waiting: &Waiting<K, T>, refusal: Option<&Rejected>) {
    for (_, waiter) in lock(waiting).take().unwrap_or_default() {
        if let Some(refusal) = refusal {
            let _ = waiter.send(Err(rejected(refusal.status.as_u16(), &refusal.reason)));
        }
    }
}

/// One stream of work, shared by the threads of an agent.
#[derive(Clone)]
pub struct Session {
    agent_id: String,
    opened: Instant,
    frames: Arc<Ordered<(Signer, mpsc::Sender<Frame>)>>,
    numbers: Arc<AtomicU64>,
    takes: Waiting<u64, Option<Assignment>>,
    beats: Waiting<Place, ()>,
}

impl Session {
    pub(crate) async fn open(caller: &Caller, agent_id: &str, watched: Watched) -> Result<Self> {
        let (send, sent) = mpsc::channel(FRAMES_AHEAD);
        let mut signer = None;

        let request = caller.call("Work", |new| {
            signer = Some(new);

            received(sent)
        })?;

        let session = Self {
            agent_id: agent_id.into(),
            opened: Instant::now(),
            frames: Arc::new(Ordered::new((signer.ok_or_else(|| anyhow!("the call was not signed"))?, send))),
            numbers: Arc::default(),
            takes: Arc::new(Mutex::new(Some(HashMap::new()))),
            beats: Arc::new(Mutex::new(Some(HashMap::new()))),
        };

        session
            .send(work_request::Kind::Hello(Hello {
                agent_id: agent_id.into(),
                running: watched.running(),
            }))
            .await?;

        let mut replies = caller.service.clone().work(request).await.map_err(failed)?.into_inner();

        match replies.message().await.map_err(failed)?.and_then(|reply| reply.kind) {
            Some(work_reply::Kind::Ready(_)) => {}
            _ => bail!("gRPC gave no answer to the first frame"),
        }

        let (takes, beats) = (session.takes.clone(), session.beats.clone());

        tokio::spawn(async move {
            let error = listen(replies, &takes, &beats, &watched).await.err();
            let refusal = error.as_ref().and_then(|error| error.downcast_ref::<Rejected>());

            end(&takes, refusal);
            end(&beats, refusal);
        });

        Ok(session)
    }

    /// Whether new work may use this stream.
    pub fn serves(&self, agent_id: &str) -> bool {
        self.agent_id == agent_id && self.opened.elapsed() < STREAM_LIFE && lock(&self.takes).is_some()
    }

    async fn send(&self, kind: work_request::Kind) -> Result<()> {
        let mut frames = self.frames.lock().await;
        let (signer, sender) = &mut *frames;
        let place = sender.reserve().await.map_err(|_| anyhow!("the stream of work ended"))?;

        place.send(signer.sign(&WorkRequest { kind: Some(kind) }));

        Ok(())
    }

    pub async fn take(&self, wait_secs: u64) -> Result<Option<Assignment>> {
        let number = self.numbers.fetch_add(1, Ordering::Relaxed);
        let offered = wait_for(&self.takes, number)?;

        self.send(work_request::Kind::Take(Take { number, wait_secs })).await?;

        offered.await.map_err(|_| anyhow!("the stream of work ended"))?
    }

    pub async fn beat(&self, task_id: u64, attempt_id: u64) -> Result<()> {
        let kept = wait_for(&self.beats, (task_id, attempt_id))?;

        self.send(work_request::Kind::Beat(Attempt {
            task_id,
            attempt_id,
        }))
        .await?;

        kept.await.map_err(|_| anyhow!("the stream of work ended"))?
    }
}

fn assignment(offer: &Offer) -> Result<Option<Assignment>> {
    accepted(offer.answer.clone().unwrap_or_default())?;

    if offer.assignment.is_empty() {
        return Ok(None);
    }

    Ok(Some(serde_json::from_slice(&offer.assignment)?))
}

async fn listen(
    mut replies: Streaming<WorkReply>,
    takes: &Waiting<u64, Option<Assignment>>,
    beats: &Waiting<Place, ()>,
    watched: &Watched,
) -> Result<()> {
    while let Some(reply) = replies.message().await.map_err(failed)? {
        match reply.kind {
            Some(work_reply::Kind::Offer(offer)) => answer(takes, &offer.number, assignment(&offer)),
            Some(work_reply::Kind::Lease(Lease {
                attempt: Some(attempt),
                answer: Some(told),
            })) => {
                let place = (attempt.task_id, attempt.attempt_id);

                if gone(&told) {
                    watched.lose(place);
                }

                answer(beats, &place, accepted(told));
            }
            _ => {}
        }
    }

    Ok(())
}

/// The attempt no longer counts: another node has the task, it was cancelled, or the server forgot this agent.
fn gone(answer: &Answer) -> bool {
    matches!(answer.status, 403 | 404 | 409)
}
