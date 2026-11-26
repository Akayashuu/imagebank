use std::cmp::{max, min};
use std::collections::VecDeque;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use futures_util::stream::{self, Stream, StreamExt};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{sleep, timeout_at};

/// How long a connection may move no bytes in either direction before it is closed.
pub(crate) const STALL_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub(crate) struct Activity {
    started: Instant,
    last_millis: Arc<AtomicU64>,
    working: Arc<AtomicUsize>,
}

impl Activity {
    pub(crate) fn new() -> Self {
        Self {
            started: Instant::now(),
            last_millis: Arc::new(AtomicU64::new(0)),
            working: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub(crate) fn work(&self) -> Work {
        self.working.fetch_add(1, Ordering::Relaxed);
        Work {
            activity: self.clone(),
        }
    }

    fn touch(&self) {
        let millis = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.last_millis.store(millis, Ordering::Relaxed);
    }

    fn idle_for(&self) -> Duration {
        let last = Duration::from_millis(self.last_millis.load(Ordering::Relaxed));
        self.started.elapsed().saturating_sub(last)
    }

    fn is_working(&self) -> bool {
        self.working.load(Ordering::Relaxed) > 0
    }
}

pub(crate) struct Work {
    activity: Activity,
}

impl Drop for Work {
    fn drop(&mut self) {
        self.activity.working.fetch_sub(1, Ordering::Relaxed);
        self.activity.touch();
    }
}

pub(crate) struct Watched<S> {
    inner: S,
    activity: Activity,
}

impl<S> Watched<S> {
    pub(crate) fn new(inner: S, activity: Activity) -> Self {
        Self { inner, activity }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Watched<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        let polled = Pin::new(&mut self.inner).poll_read(cx, buf);
        if matches!(polled, Poll::Ready(Ok(()))) && buf.filled().len() > before {
            self.activity.touch();
        }
        polled
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Watched<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let polled = Pin::new(&mut self.inner).poll_write(cx, buf);
        if matches!(polled, Poll::Ready(Ok(written)) if written > 0) {
            self.activity.touch();
        }
        polled
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

pub(crate) async fn stalled(activity: Activity) {
    quiet_for(activity, STALL_TIMEOUT).await;
}

async fn quiet_for(activity: Activity, limit: Duration) {
    loop {
        if activity.is_working() {
            sleep(limit).await;
            continue;
        }
        let idle = activity.idle_for();
        if idle >= limit {
            return;
        }
        sleep(limit.saturating_sub(idle)).await;
    }
}

pub(crate) const BODY_FLOOR_BYTES_PER_SECOND: u64 = 16 * 1024;
pub(crate) const BODY_GRACE: Duration = Duration::from_secs(5);
pub(crate) const BODY_WINDOW_SECONDS: u64 = 5;
pub(crate) const BODY_WINDOW_MIN_BYTES: u64 = BODY_FLOOR_BYTES_PER_SECOND * BODY_WINDOW_SECONDS;
/// How long a request body may go without a chunk before it is cut with 408, which frees its budget at once.
pub(crate) const BODY_STALL_TIMEOUT: Duration = Duration::from_secs(2);

/// Request body bytes that may be received at once across the server, charged as they arrive.
pub(crate) const MAX_IN_FLIGHT_BODY_BYTES: usize = 128 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct BodyBudget {
    bytes: Arc<Semaphore>,
}

impl BodyBudget {
    pub(crate) fn new() -> Self {
        Self {
            bytes: Arc::new(Semaphore::new(MAX_IN_FLIGHT_BODY_BYTES)),
        }
    }

    pub(crate) fn charge(&self, amount: usize) -> Result<OwnedSemaphorePermit, BodyBudgetExceeded> {
        u32::try_from(amount)
            .ok()
            .and_then(|count| Arc::clone(&self.bytes).try_acquire_many_owned(count).ok())
            .ok_or(BodyBudgetExceeded)
    }
}

#[derive(Debug, Error)]
#[error("the request bodies in flight exceed the server budget")]
pub(crate) struct BodyBudgetExceeded;

pub(crate) fn paced(body: Body, budget: Duration, bodies: BodyBudget) -> Body {
    let started = Instant::now();
    let ends = started.checked_add(budget).unwrap_or(started);
    Body::from_stream(paced_chunks(body.into_data_stream(), started, ends, bodies))
}

struct Pacing<S> {
    chunks: S,
    started: Instant,
    ends: Instant,
    arrivals: VecDeque<(u64, u64)>,
    quiet_since: Option<Instant>,
    bodies: BodyBudget,
    charged: Option<OwnedSemaphorePermit>,
}

fn paced_chunks<S>(
    chunks: S,
    started: Instant,
    ends: Instant,
    bodies: BodyBudget,
) -> impl Stream<Item = Result<Bytes, axum::Error>>
where
    S: Stream<Item = Result<Bytes, axum::Error>> + Unpin,
{
    let pacing = Pacing {
        chunks,
        started,
        ends,
        arrivals: VecDeque::new(),
        quiet_since: None,
        bodies,
        charged: None,
    };
    stream::unfold(pacing, next_paced)
}

impl<S> Pacing<S> {
    fn second_of(&self, now: Instant) -> u64 {
        now.saturating_duration_since(self.started).as_secs()
    }

    fn next_check(&self, now: Instant) -> (u64, Instant) {
        let check = max(BODY_GRACE.as_secs(), self.second_of(now).saturating_add(1));
        let due = self
            .started
            .checked_add(Duration::from_secs(check))
            .unwrap_or(self.ends);
        (check, due)
    }

    fn window_holds(&mut self, check: u64) -> bool {
        let oldest = check.saturating_sub(BODY_WINDOW_SECONDS);
        while self.arrivals.front().is_some_and(|&(second, _)| second < oldest) {
            self.arrivals.pop_front();
        }
        let delivered = self
            .arrivals
            .iter()
            .filter(|&&(second, _)| second < check)
            .fold(0_u64, |total, &(_, bytes)| total.saturating_add(bytes));
        delivered >= BODY_WINDOW_MIN_BYTES
    }

    fn record(&mut self, bytes: usize, now: Instant) {
        let second = self.second_of(now);
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
        match self.arrivals.back_mut() {
            Some((last, total)) if *last == second => *total = total.saturating_add(bytes),
            _ => self.arrivals.push_back((second, bytes)),
        }
    }
}

async fn next_paced<S>(mut pacing: Pacing<S>) -> Option<(Result<Bytes, axum::Error>, Pacing<S>)>
where
    S: Stream<Item = Result<Bytes, axum::Error>> + Unpin,
{
    loop {
        let quiet_since = *pacing.quiet_since.get_or_insert_with(Instant::now);
        let stall_due = quiet_since.checked_add(BODY_STALL_TIMEOUT).unwrap_or(pacing.ends);
        let (check, check_due) = pacing.next_check(Instant::now());
        let due = min(min(stall_due, check_due), pacing.ends);
        match timeout_at(due.into(), pacing.chunks.next()).await {
            Ok(Some(Ok(chunk))) => {
                pacing.quiet_since = None;
                return match pacing.bodies.charge(chunk.len()) {
                    Ok(permit) => {
                        pacing.record(chunk.len(), Instant::now());
                        match pacing.charged.as_mut() {
                            Some(held) => held.merge(permit),
                            None => pacing.charged = Some(permit),
                        }
                        Some((Ok(chunk), pacing))
                    }
                    Err(exceeded) => Some((Err(axum::Error::new(exceeded)), pacing)),
                };
            }
            Ok(Some(Err(error))) => return Some((Err(error), pacing)),
            Ok(None) => return None,
            Err(_elapsed) => {
                let is_window_check = check_due < stall_due && check_due < pacing.ends;
                if !is_window_check || !pacing.window_holds(check) {
                    return Some((Err(too_slow()), pacing));
                }
            }
        }
    }
}

fn too_slow() -> axum::Error {
    axum::Error::new(io::Error::new(
        io::ErrorKind::TimedOut,
        "the request body arrives too slowly",
    ))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::time::timeout;

    use super::{Activity, quiet_for};

    const LIMIT: Duration = Duration::from_millis(100);
    const SLACK: Duration = Duration::from_millis(400);

    #[tokio::test]
    async fn a_connection_busy_in_a_handler_is_not_quiet() {
        let activity = Activity::new();
        let work = activity.work();
        let outcome = timeout(SLACK, quiet_for(activity.clone(), LIMIT)).await;
        assert!(outcome.is_err(), "handler compute is not client silence");
        drop(work);
        timeout(SLACK, quiet_for(activity, LIMIT))
            .await
            .expect("once the handler returns, the silence counts again");
    }
}
