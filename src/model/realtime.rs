use std::sync::OnceLock;

use tokio::sync::broadcast;

static TX: OnceLock<broadcast::Sender<String>> = OnceLock::new();

fn channel() -> &'static broadcast::Sender<String> {
    TX.get_or_init(|| broadcast::channel(256).0)
}

/// Publish a JSON event to all connected WebSocket clients.
pub async fn publish(event: &str, payload: serde_json::Value) {
    let msg = serde_json::json!({ "event": event, "data": payload }).to_string();
    let _ = channel().send(msg);
}

pub fn subscribe() -> broadcast::Receiver<String> {
    channel().subscribe()
}
