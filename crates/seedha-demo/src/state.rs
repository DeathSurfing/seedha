use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use tokio::sync::{broadcast, RwLock};

use crate::{events::DemoEvent, model::ModelClient};

#[derive(Clone)]
pub struct AppState {
    events: Arc<RwLock<Vec<DemoEvent>>>,
    tx: broadcast::Sender<DemoEvent>,
    running: Arc<AtomicBool>,
    model: Arc<dyn ModelClient>,
}

impl AppState {
    pub fn new(model: Arc<dyn ModelClient>) -> Self {
        let (tx, _) = broadcast::channel(256);

        Self {
            events: Arc::new(RwLock::new(Vec::new())),
            tx,
            running: Arc::new(AtomicBool::new(false)),
            model,
        }
    }

    pub async fn emit(&self, event: DemoEvent) {
        self.events.write().await.push(event.clone());
        let _ = self.tx.send(event);
    }

    pub async fn history(&self) -> Vec<DemoEvent> {
        self.events.read().await.clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DemoEvent> {
        self.tx.subscribe()
    }

    pub fn model(&self) -> &Arc<dyn ModelClient> {
        &self.model
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn try_start(&self) -> bool {
        !self.running.swap(true, Ordering::SeqCst)
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
    }

    pub async fn reset(&self) {
        self.events.write().await.clear();
    }
}
