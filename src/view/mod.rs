//! View layer: the interfaces that expose the panel to the outside world.
//!
//! * `api` / `hosting_api` — HTTP handlers (request parsing, status codes,
//!   response shaping). All logic lives in `presenter` or `model`.
//! * `cli` — the `rspanel <command>` interface for the server shell.
//!
//! The static web UI under `web/` is the browser-side view of the same system.

pub mod accounts_api;
pub mod api;
pub mod cli;
pub mod hosting_api;
pub mod link_api;
pub mod plugins_api;
pub mod http;
pub mod software_api;
pub mod system_api;
