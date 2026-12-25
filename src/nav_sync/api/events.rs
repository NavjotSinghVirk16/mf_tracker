use crate::auth::AuthenticatedUser;
use crate::state::AppState;
use axum::{extract::State, response::sse::{Event, KeepAlive, Sse}};
use std::{convert::Infallible, time::Duration};

struct NavBroadcastStream(tokio::sync::broadcast::Receiver<String>);

impl futures_util::Stream for NavBroadcastStream {
    type Item = Result<Event, Infallible>;
    fn poll_next(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Option<Self::Item>> {
        match self.0.try_recv() {
            Ok(msg) => std::task::Poll::Ready(Some(Ok(Event::default().event("nav_updated").data(msg)))),
            Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => { cx.waker().wake_by_ref(); std::task::Poll::Pending }
            Err(tokio::sync::broadcast::error::TryRecvError::Closed) => std::task::Poll::Ready(None),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty) => {
                let (waker, mut rx) = (cx.waker().clone(), self.0.resubscribe());
                tokio::spawn(async move { let _ = rx.recv().await; waker.wake(); });
                std::task::Poll::Pending
            }
        }
    }
}

pub async fn stream_nav_events(State(state): State<AppState>, _auth: AuthenticatedUser) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let keepalive_secs = crate::admin_ops::config::AdminOpsConfig::load().sse_keepalive_secs.max(5);
    Sse::new(NavBroadcastStream(state.nav_events_tx.subscribe())).keep_alive(KeepAlive::new().interval(Duration::from_secs(keepalive_secs)))
}
