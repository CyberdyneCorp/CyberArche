//! The server that speaks the interface of Pyloros in the tests of the providers, with the
//! module that it needs.

use crate::upstream as support;

#[path = "../../../../providers/tests/providers/fake_pyloros.rs"]
pub mod fake_pyloros;
