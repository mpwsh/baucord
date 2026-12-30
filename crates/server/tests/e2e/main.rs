//! End-to-end server tests on the in-process network: a real
//! `ChatServer` and real client `Driver`s, every message crossing the
//! simulated wire through the full QUIC stack, on a fake clock. One
//! module per concern, one test target.

mod common;
mod db;

mod admission;
mod channels;
mod dms;
mod files;
mod history;
mod media;
mod moderation;
mod panel;
mod persistence;
mod profiles;
mod recording;
mod safety;
