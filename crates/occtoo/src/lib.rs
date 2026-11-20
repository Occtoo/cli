//! Rust client for the Occtoo API.
//!
//! The crate talks to Occtoo over HTTP and nothing else: it never reads the environment, the
//! terminal or the OS keychain. The caller decides where credentials come from and where a
//! [`Session`] is kept.

#![warn(missing_docs)]

mod auth;
mod client;
mod error;
mod events;
mod sources;

pub use auth::{AUTH_URL, Authority, Credential, DeviceCode, Session};
pub use client::{API_URL, Client, http_client};
pub use error::Error;
pub use events::{Event, EventStream};
pub use sources::{
    EntryValue, IngestReceipt, NewSource, PropertyDefinition, PropertyType, Source, SourceChanges,
    SourceEntry, SourceFilter, SourceProperty, SourceStatus, SourceType,
};
