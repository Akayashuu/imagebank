use std::cmp::{max, min};
use std::collections::VecDeque;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use futures_util::stream::{self, Stream, StreamExt};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf};
use tokio::runtime::Handle;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{sleep, timeout, timeout_at};

use crate::routes::MAX_BODY_BYTES;

pub(crate) const STALL_TIMEOUT: Duration = Duration::from_secs(30);
pub(crate) const DRAIN_BOUND: Duration = Duration::from_secs(5);
const DRAIN_BYTES: usize = MAX_BODY_BYTES;
const DRAIN_CHUNK_BYTES: usize = 64 * 1024;

#[derive(Clone)]
pub(crate) struct Activity {
    started: Instant,
    last_millis: Arc<AtomicU64>,
    working: Arc<AtomicUsize>,
    unread: Arc<AtomicBool>,
}

impl Activity {
    pub(crate) fn new() -> Self {
        Self {
            started: Instant::now(),
            last_millis: Arc::new(AtomicU64::new(0)),
            working: Arc::new(AtomicUsize::new(0)),
            unread: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) fn leave_unread(&self) {
        self.unread.store(true, Ordering::Relaxed);
    }

    fn has_unread(&self) -> bool {
        self.unread.load(Ordering::Relaxed)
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

pub(crate) struct Watched<S: AsyncRead + AsyncWrite + Unpin + Send + 'static, H: Unpin + Send + 'static> {
    inner: Option<S>,
    hold: Option<H>,
    activity: Activity,
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send + 'static, H: Unpin + Send + 'static> Watched<S, H> {
    pub(crate) fn new(inner: S, activity: Activity, hold: H) -> Self {
        Self {
            inner: Some(inner),
            hold: Some(hold),
            activity,
        }
    }

    fn pinned(&mut self) -> io::Result<Pin<&mut S>> {
        self.inner
            .as_mut()
            .map(Pin::new)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotConnected))
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send + 'static, H: Unpin + Send + 'static> Drop for Watched<S, H> {
    fn drop(&mut self) {
        if !self.activity.has_unread() {
            return;
        }
        let (Some(inner), Some(hold)) = (self.inner.take(), self.hold.take()) else {
            return;
        };
        if let Ok(runtime) = Handle::try_current() {
            runtime.spawn(drain(inner, hold));
        }
    }
}

async fn drain<S: AsyncRead + Unpin, H: Send + 'static>(mut inner: S, _hold: H) {
    timeout(DRAIN_BOUND, discard(&mut inner))
        .await
        .unwrap_or_default();
}

async fn discard<S: AsyncRead + Unpin>(inner: &mut S) {
    let mut buffer = vec![0_u8; DRAIN_CHUNK_BYTES];
    let mut remaining = DRAIN_BYTES;
    while remaining > 0 {
        match inner.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(read) => remaining = remaining.saturating_sub(read),
        }
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send + 'static, H: Unpin + Send + 'static> AsyncRead
    for Watched<S, H>
{
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let before = buf.filled().len();
        let polled = match this.pinned() {
            Ok(inner) => inner.poll_read(cx, buf),
            Err(error) => Poll::Ready(Err(error)),
        };
        if matches!(polled, Poll::Ready(Ok(()))) && buf.filled().len() > before {
            this.activity.touch();
        }
        polled
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send + 'static, H: Unpin + Send + 'static> AsyncWrite
    for Watched<S, H>
{
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let polled = match this.pinned() {
            Ok(inner) => inner.poll_write(cx, buf),
            Err(error) => Poll::Ready(Err(error)),
        };
        if matches!(polled, Poll::Ready(Ok(written)) if written > 0) {
            this.activity.touch();
        }
        polled
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut().pinned() {
            Ok(inner) => inner.poll_flush(cx),
            Err(error) => Poll::Ready(Err(error)),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut().pinned() {
            Ok(inner) => inner.poll_shutdown(cx),
            Err(error) => Poll::Ready(Err(error)),
        }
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
pub(crate) const BODY_STALL_TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) const MAX_IN_FLIGHT_BODY_BYTES: usize = 128 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct BodyBudget {
    bytes: Arc<Semaphore>,
}

impl BodyBudget {
    pub(crate) fn new() -> Self {
        Self::limited_to(MAX_IN_FLIGHT_BODY_BYTES)
    }

    pub(crate) fn limited_to(bytes: usize) -> Self {
        Self {
            bytes: Arc::new(Semaphore::new(bytes)),
        }
    }

    pub(crate) fn charge(&self, amount: usize) -> Result<OwnedSemaphorePermit, BodyBudgetExceeded> {
        u32::try_from(amount)
            .ok()
            .and_then(|count| Arc::clone(&self.bytes).try_acquire_many_owned(count).ok())
            .ok_or(BodyBudgetExceeded)
    }

    #[cfg(test)]
    pub(crate) fn available(&self) -> usize {
        self.bytes.available_permits()
    }
}

#[derive(Debug, Error)]
#[error("the request bodies in flight exceed the server budget")]
pub(crate) struct BodyBudgetExceeded;

#[derive(Clone, Default)]
pub(crate) struct PrepaidBytes {
    unfilled: Arc<AtomicUsize>,
}

impl PrepaidBytes {
    fn draw(&self, amount: usize) -> usize {
        let previous = self
            .unfilled
            .update(Ordering::AcqRel, Ordering::Acquire, |unfilled| {
                unfilled.saturating_sub(amount)
            });
        previous.min(amount)
    }
}

#[derive(Clone)]
pub(crate) struct Prepayment {
    bodies: BodyBudget,
    prepaid: PrepaidBytes,
}

impl Prepayment {
    pub(crate) fn new(bodies: BodyBudget, prepaid: PrepaidBytes) -> Self {
        Self { bodies, prepaid }
    }

    pub(crate) fn prepay(&self, amount: usize) -> Option<PrepaidCharge> {
        let permit = self.bodies.charge(amount).ok()?;
        Some(PrepaidCharge {
            permit,
            ledger: self.prepaid.clone(),
        })
    }

    pub(crate) fn settle(
        &self,
        unfilled_room: usize,
    ) -> Result<Option<OwnedSemaphorePermit>, BodyBudgetExceeded> {
        let left = self.prepaid.unfilled.swap(0, Ordering::AcqRel);
        match unfilled_room.saturating_sub(left) {
            0 => Ok(None),
            drawn_by_later_parts => self.bodies.charge(drawn_by_later_parts).map(Some),
        }
    }
}

pub(crate) struct PrepaidCharge {
    permit: OwnedSemaphorePermit,
    ledger: PrepaidBytes,
}

impl PrepaidCharge {
    pub(crate) fn credited(self) -> OwnedSemaphorePermit {
        self.ledger
            .unfilled
            .fetch_add(self.permit.num_permits(), Ordering::AcqRel);
        self.permit
    }
}

pub(crate) fn paced(
    body: Body,
    budget: Duration,
    bodies: BodyBudget,
    prepaid: PrepaidBytes,
    activity: Option<Activity>,
) -> Body {
    let started = Instant::now();
    let ends = started.checked_add(budget).unwrap_or(started);
    Body::from_stream(paced_chunks(
        body.into_data_stream(),
        started,
        ends,
        Charging { bodies, prepaid },
        activity,
    ))
}

struct Pacing<S> {
    chunks: S,
    started: Instant,
    ends: Instant,
    arrivals: VecDeque<(u64, u64)>,
    quiet_since: Option<Instant>,
    charging: Charging,
    activity: Option<Activity>,
    charged: Option<OwnedSemaphorePermit>,
}

struct Charging {
    bodies: BodyBudget,
    prepaid: PrepaidBytes,
}

impl Charging {
    fn charge(&self, arrived: usize) -> Result<OwnedSemaphorePermit, BodyBudgetExceeded> {
        let covered = self.prepaid.draw(arrived);
        self.bodies.charge(arrived.saturating_sub(covered))
    }
}

fn paced_chunks<S>(
    chunks: S,
    started: Instant,
    ends: Instant,
    charging: Charging,
    activity: Option<Activity>,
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
        charging,
        activity,
        charged: None,
    };
    stream::unfold(pacing, next_paced)
}

impl<S> Pacing<S> {
    fn leave_unread(&self) {
        if let Some(activity) = &self.activity {
            activity.leave_unread();
        }
    }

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
                return match pacing.charging.charge(chunk.len()) {
                    Ok(permit) => {
                        pacing.record(chunk.len(), Instant::now());
                        match pacing.charged.as_mut() {
                            Some(held) => held.merge(permit),
                            None => pacing.charged = Some(permit),
                        }
                        Some((Ok(chunk), pacing))
                    }
                    Err(exceeded) => {
                        pacing.leave_unread();
                        Some((Err(axum::Error::new(exceeded)), pacing))
                    }
                };
            }
            Ok(Some(Err(error))) => return Some((Err(error), pacing)),
            Ok(None) => return None,
            Err(_elapsed) => {
                let is_window_check = check_due < stall_due && check_due < pacing.ends;
                if !is_window_check || !pacing.window_holds(check) {
                    pacing.leave_unread();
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
