use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{anyhow, Result};
use tokio::sync::{mpsc, oneshot, Mutex as Ordered};
use tonic::Streaming;

use crate::client::{failed, received, Caller, STREAM_LIFE};
use crate::wire::{Answer, Frame, LogPart};
use crate::work::lock;
use crate::Signer;

const FRAMES_AHEAD: usize = 64;
const ENDED: &str = "the stream of logs ended";

type Waiting = Arc<Mutex<Option<VecDeque<oneshot::Sender<Result<Answer>>>>>>;

/// One stream for the parts of every log. The server answers them in the order they were sent.
#[derive(Clone)]
pub(crate) struct Logs {
    opened: Instant,
    frames: Arc<Ordered<(Signer, mpsc::Sender<Frame>)>>,
    waiting: Waiting,
}

impl Logs {
    pub async fn open(caller: &Caller) -> Result<Self> {
        let (send, sent) = mpsc::channel(FRAMES_AHEAD);
        let mut signer = None;

        let request = caller.call("Log", |new| {
            signer = Some(new);

            received(sent)
        })?;

        let answers = caller.service.clone().log(request).await.map_err(failed)?.into_inner();
        let waiting = Waiting::new(Mutex::new(Some(VecDeque::new())));

        tokio::spawn(listen(answers, waiting.clone()));

        Ok(Self {
            opened: Instant::now(),
            frames: Arc::new(Ordered::new((signer.ok_or_else(|| anyhow!("the call was not signed"))?, send))),
            waiting,
        })
    }

    /// Whether a new part may use this stream.
    pub fn open_for_more(&self) -> bool {
        self.opened.elapsed() < STREAM_LIFE && lock(&self.waiting).is_some()
    }

    pub fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.waiting, &other.waiting)
    }

    pub async fn send(&self, part: &LogPart) -> Result<Answer> {
        let answered = {
            let mut frames = self.frames.lock().await;
            let (signer, sender) = &mut *frames;
            let place = sender.reserve().await.map_err(|_| anyhow!(ENDED))?;
            let (answer, answered) = oneshot::channel();

            lock(&self.waiting).as_mut().ok_or_else(|| anyhow!(ENDED))?.push_back(answer);
            place.send(signer.sign(part));

            answered
        };

        answered.await.map_err(|_| anyhow!(ENDED))?
    }
}

async fn listen(mut answers: Streaming<Answer>, waiting: Waiting) {
    let ended = loop {
        match answers.message().await {
            Ok(Some(answer)) => {
                let first = lock(&waiting).as_mut().and_then(VecDeque::pop_front);

                if let Some(first) = first {
                    let _ = first.send(Ok(answer));
                }
            }
            Ok(None) => break None,
            Err(status) => break Some(status),
        }
    };

    for waiter in lock(&waiting).take().unwrap_or_default() {
        if let Some(status) = &ended {
            let _ = waiter.send(Err(failed(status.clone())));
        }
    }
}
