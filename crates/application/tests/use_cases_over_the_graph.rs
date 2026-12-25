//! The use-case tests once more, with access decided by the relationship graph instead of
//! the local rules (relationship-permissions spec). `World` sees in which of the two test
//! programs it is.
#![allow(clippy::unwrap_used)]

#[path = "use_cases/main.rs"]
mod use_cases;

// The modules name each other from the root.
use use_cases::*;

const _: () = assert!(world::IS_OVER_THE_GRAPH);
