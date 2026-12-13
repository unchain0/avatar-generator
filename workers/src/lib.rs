//! Avatar generator on Cloudflare Workers.
//!
//! The pure modules (`contract`, `budget`, `waves`, `zipstream`, `html`,
//! `texts`) build and test on the host. `app` holds the Workers bindings and is
//! compiled only for wasm32, so `cargo test` proves the contract without a
//! Workers runtime.

pub mod budget;
pub mod contract;
pub mod html;
pub mod retry;
pub mod texts;
pub mod waves;
pub mod zipstream;

#[cfg(target_arch = "wasm32")]
mod app;

#[cfg(target_arch = "wasm32")]
pub use app::*;
