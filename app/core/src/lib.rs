//! Portable domain rules. Keep framework, persistence and OS dependencies outside.
#![forbid(unsafe_code)]
pub mod activity;
pub mod adaptive;
pub mod health;
pub mod lifecycle;
pub mod media;
pub mod replay;
pub mod search;
pub mod view;
