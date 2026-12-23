//! Application layer: use cases over ports. Adapters implement the ports and
//! call the use cases; nothing here performs I/O itself.

pub mod assembly;
pub mod authn;
pub mod authz;
pub mod error;
pub mod jobs;
pub mod kernel;
pub mod memory;
pub mod ports;
pub mod use_cases;

pub use assembly::UseCases;
pub use error::{AppError, AppResult};
