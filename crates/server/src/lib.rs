//! Puts the service together: settings, the adapters they select, and the
//! roles a process can take.

mod access;
mod container;
mod environment;
mod schedulers;
mod serve;
mod settings;

pub use access::access_setup;
pub use container::{Chosen, Container, Overrides};
pub use environment::Environment;
pub use schedulers::{repeat, start_schedulers};
pub use serve::{api, api_state, mcp, serve, work};
pub use settings::{Backend, Schedule, Settings};
