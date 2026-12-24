use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

type PendingCalls = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>;

pub struct Cdp {
    tx: mpsc::UnboundedSender<String>,
    pending: PendingCalls,
    next_id: AtomicU64,
}

impl Cdp {
    pub async fn connect(ws_url: &str) -> Result<Self, String> {
        let (ws, _) = tokio::time::timeout(Duration::from_secs(10), connect_async(ws_url))
            .await
            .map_err(|_| format!("CDP connect timeout: {ws_url}"))?
            .map_err(|e| format!("CDP connect {ws_url}: {e}"))?;
        let (mut sink, mut stream) = ws.split();
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
        let pending: PendingCalls = Arc::new(Mutex::new(HashMap::new()));
        let pending_reader = pending.clone();

        tokio::spawn(async move {
            while let Some(text) = out_rx.recv().await {
                if sink.send(Message::Text(text)).await.is_err() {
                    break;
                }
            }
        });

        tokio::spawn(async move {
            while let Some(msg) = stream.next().await {
                match msg {
                    Ok(Message::Text(text)) => {
                        if let Ok(v) = serde_json::from_str::<Value>(&text) {
                            if let Some(id) = v.get("id").and_then(|x| x.as_u64()) {
                                let tx = pending_reader.lock().await.remove(&id);
                                if let Some(tx) = tx {
                                    let _ = tx.send(match v.get("error") {
                                        Some(err) => Err(err.to_string()),
                                        None => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
                                    });
                                }
                            }
                        }
                    }
                    Ok(Message::Close(_)) | Err(_) => break,
                    _ => {}
                }
            }
            let mut map = pending_reader.lock().await;
            for (_, tx) in map.drain() {
                let _ = tx.send(Err("CDP connection closed".into()));
            }
        });

        Ok(Self {
            tx: out_tx,
            pending,
            next_id: AtomicU64::new(1),
        })
    }

    pub async fn call(
        &self,
        method: &str,
        params: Value,
        session: Option<&str>,
    ) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let mut msg = json!({ "id": id, "method": method, "params": params });
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        self.tx
            .send(msg.to_string())
            .map_err(|_| "CDP writer closed".to_string())?;
        match tokio::time::timeout(Duration::from_secs(30), rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("CDP response channel dropped".into()),
            Err(_) => {
                self.pending.lock().await.remove(&id);
                Err(format!("CDP timeout: {method}"))
            }
        }
    }

    pub async fn call_session(
        &self,
        session: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, String> {
        self.call(method, params, Some(session)).await
    }
}
