use crate::state::{AppState, AuthenticatedUser};
use axum::{extract::State, response::sse::{Event, KeepAlive, Sse}};
use std::{convert::Infallible, time::Duration};

struct NavBroadcastStream {
    rx: tokio::sync::broadcast::Receiver<String>,
    shutdown_rx: tokio::sync::watch::Receiver<bool>,
    user_id: String,
    identity: Option<std::sync::Arc<dyn crate::state::IdentityProvider>>,
}

impl NavBroadcastStream {
    fn can_receive_for(&self, target: &str) -> bool {
        match &self.identity {
            Some(id) => id.can_receive_live_event(&self.user_id, target),
            None => target.is_empty() || target == self.user_id,
        }
    }
}

impl futures_util::Stream for NavBroadcastStream {
    type Item = Result<Event, Infallible>;
    fn poll_next(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<Self::Item>> {
        if *self.shutdown_rx.borrow() {
            return std::task::Poll::Ready(None);
        }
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
                    let (waker, mut rx, mut s_rx) = (cx.waker().clone(), self.rx.resubscribe(), self.shutdown_rx.clone());
                    tokio::spawn(async move {
                        tokio::select! {
                            _ = rx.recv() => {},
                            _ = s_rx.changed() => {},
                        }
                        waker.wake();
                    });
                    return std::task::Poll::Pending;
                }
            }
        }
    }
}

pub async fn stream_nav_events(State(state): State<AppState>, auth: AuthenticatedUser) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let keepalive_secs = crate::nav_sync::config::NavSyncConfig::load().sse_keepalive_secs.max(5);
    let stream = NavBroadcastStream { rx: state.nav_events_tx.subscribe(), shutdown_rx: state.shutdown_rx.clone(), user_id: auth.user_id, identity: state.identity_provider.clone() };
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(keepalive_secs)))
}
