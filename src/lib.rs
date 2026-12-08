// The whatsapp-rust client futures are deep; the Send check on the API handlers
// needs more than the default recursion limit (upstream uses the same value).
#![recursion_limit = "512"]

pub mod api;
pub mod bridge;
pub mod bridge_events;
pub mod dedup;
pub mod download;
pub mod instance_lock;
pub mod mcp;
pub mod media_utils;
pub mod outbound;
pub mod polls;
pub mod qr;
pub mod read_receipts;
pub mod storage;
pub mod transcribe;
