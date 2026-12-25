use crate::auth::AuthenticatedUser;
use crate::state::AppState;
use axum::{extract::State, response::sse::{Event, KeepAlive, Sse}};
use std::{convert::Infallible, time::Duration};

struct NavBroadcastStream {
    rx: tokio::sync::broadcast::Receiver<String>,
    user_id: String,
    auth_db: std::sync::Arc<std::sync::Mutex<rusqlite::Connection>>,
}

impl NavBroadcastStream {
    fn is_live_enabled(&self) -> bool {
        self.auth_db.lock().ok().and_then(|c| {
            c.query_row("SELECT live_updates_enabled FROM users WHERE user_id = ?1", [self.user_id.as_str()], |r| r.get::<_, i64>(0)).ok()
        }).unwrap_or(1) != 0
    }

    fn can_receive_for(&self, target: &str) -> bool {
        if !self.is_live_enabled() { return false; }
        if target.is_empty() || target == self.user_id { return true; }
        self.auth_db.lock().ok().and_then(|c| {
            c.query_row("SELECT COUNT(*) FROM portfolio_shares WHERE owner_user_id = ?1 AND viewer_user_id = ?2", [target, self.user_id.as_str()], |r| r.get::<_, i64>(0)).ok()
        }).unwrap_or(0) > 0
    }
}

impl futures_util::Stream for NavBroadcastStream {
    type Item = Result<Event, Infallible>;
    fn poll_next(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<Self::Item>> {
        loop {
            match self.rx.try_recv() {
                Ok(msg) => {
                    let target = serde_json::from_str::<serde_json::Value>(&msg).ok().and_then(|v| v["user_id"].as_str().map(str::to_string)).unwrap_or_default();
                    if !self.can_receive_for(&target) { continue; }
                    let ev_name = if msg.starts_with('{') { "app_event" } else { "nav_updated" };
                    return std::task::Poll::Ready(Some(Ok(Event::default().event(ev_name).data(msg))));
                }
                Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::TryRecvError::Closed) => return std::task::Poll::Ready(None),
                Err(tokio::sync::broadcast::error::TryRecvError::Empty) => {
                    let (waker, mut rx) = (cx.waker().clone(), self.rx.resubscribe());
                    tokio::spawn(async move { let _ = rx.recv().await; waker.wake(); });
                    return std::task::Poll::Pending;
                }
            }
        }
    }
}

pub async fn stream_nav_events(State(state): State<AppState>, auth: AuthenticatedUser) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let keepalive_secs = crate::nav_sync::config::NavSyncConfig::load().sse_keepalive_secs.max(5);
    let stream = NavBroadcastStream { rx: state.nav_events_tx.subscribe(), user_id: auth.user_id, auth_db: state.auth_db.clone() };
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(keepalive_secs)))
}
