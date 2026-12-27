//! Standalone QA only. No native panel, renderer, desktop or IPC.
//! Alias this test crate so the view's normal model import resolves.
extern crate self as hoek_core;
#[path = "overview_model.rs"]
pub mod overview_model;
#[path = "overview_view.rs"]
mod overview_view;
