//! A message is typed once, also when the page sends it again because the connection broke before the answer came.

use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
    time::Duration,
};

use deskroost_proto::{AgentReply, ApiError};
use futures_util::{
    FutureExt,
    future::{BoxFuture, Shared},
};
use tokio::time::Instant;

/// Longer than a page tries.
const KEPT: Duration = Duration::from_secs(20 * 60);

type Answer = Result<AgentReply, ApiError>;
type Work = Shared<BoxFuture<'static, Answer>>;

#[derive(Default)]
pub struct Once(Mutex<HashMap<String, (Instant, Work)>>);

impl Once {
    /// The answer of the first request with this name. The work goes on when nobody waits for it any more.
    pub async fn run(
        &self,
        name: String,
        work: impl Future<Output = Answer> + Send + 'static,
    ) -> Answer {
        let answer = {
            let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            all.retain(|_, (since, _)| since.elapsed() < KEPT);
            let start = || {
                let task = tokio::spawn(work);
                let answer = async move { task.await.unwrap_or(Err(ApiError::Internal)) };
                (Instant::now(), answer.boxed().shared())
            };
            all.entry(name).or_insert_with(start).1.clone()
        };
        answer.await
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use tokio::time::{sleep, timeout};

    use super::*;

    #[tokio::test]
    async fn sent_again_it_is_done_once() {
        let (once, done) = (Once::default(), Arc::new(AtomicUsize::new(0)));
        let work = || {
            let done = done.clone();
            async move {
                sleep(Duration::from_millis(100)).await;
                done.fetch_add(1, Ordering::SeqCst);
                Ok(AgentReply::Done)
            }
        };
        // The connection breaks in the middle of it.
        let first = once.run("a".into(), work());
        assert!(timeout(Duration::from_millis(20), first).await.is_err());
        for _ in 0..2 {
            assert!(once.run("a".into(), work()).await.is_ok());
        }
        assert_eq!(done.load(Ordering::SeqCst), 1);
        once.run("b".into(), work()).await.unwrap();
        assert_eq!(done.load(Ordering::SeqCst), 2);
    }
}
