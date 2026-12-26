//! Puts the service together: settings, the adapters they select, and the
//! roles a process can take.

mod access;
mod access_comparison;
mod access_decisions;
mod access_relay;
mod container;
mod environment;
mod schedulers;
mod serve;
mod settings;

pub use access::{access_setup, access_sync, queue_all_access, verify_access};
pub use access_decisions::start_access_decisions;
pub use access_relay::{start_access_relay, until_comparison};
pub use container::{Chosen, Container, Overrides};
pub use environment::Environment;
pub use schedulers::{repeat, start_schedulers};
pub use serve::{api, api_state, mcp, serve, work};
pub use settings::{AccessDecisions, Backend, Schedule, Settings};
