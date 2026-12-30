//! Placeholder until the engines are written.
use crate::doc::Doc;
use crate::store::{Settings, Store};
use std::sync::Arc;
pub struct Speech {
    pub error: Option<String>,
}
impl Speech {
    pub fn new(_: &Store, _: Arc<dyn Fn() + Send + Sync>) -> Speech {
        Speech { error: None }
    }
    pub fn poll(&mut self) -> bool {
        false
    }
    pub fn set_doc(&mut self, _: Arc<Doc>) {}
    pub fn stop(&mut self) {}
    pub fn active(&self) -> bool {
        false
    }
    pub fn paused(&self) -> bool {
        false
    }
    pub fn waiting(&self) -> bool {
        false
    }
    pub fn voice_name(&self) -> &str {
        ""
    }
    pub fn toggle(&mut self) {}
    pub fn skip(&mut self, _: i32) {}
    pub fn set_rate(&mut self, _: f32) {}
    pub fn start(&mut self, _: u32, _: &Settings) {}
    pub fn tick(&mut self, _: f32) -> bool {
        false
    }
    pub fn sentence(&self) -> Option<(u32, u32)> {
        None
    }
    pub fn word(&self) -> Option<(u32, u32)> {
        None
    }
    pub fn next_change(&self) -> Option<f32> {
        None
    }
}
