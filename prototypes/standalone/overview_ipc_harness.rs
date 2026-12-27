//! Source-only overview and read-only IPC pure tests; no actual pipe or GUI.
extern crate self as hoek_core;
#[path = "overview_model.rs"]
pub mod overview_model;
#[path = "overview_view.rs"]
mod overview_view;
#[path = "protocol_model.rs"]
pub mod protocol_model;
#[path = "wire_frame.rs"]
pub mod wire_frame;
#[path = "read_only_ipc.rs"]
mod read_only_ipc;
