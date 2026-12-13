//! Re-export of the standalone decoder crate plus the remake-side glue.
//!
//! The parsing crate in this directory has no dependency on this binary's
//! embedded assets, so it stays unit-testable on Windows where the full test
//! binary exceeds the PE image limit. Glue that needs `Director` lives here.

pub use clannad_legacy::*;

pub mod slots;
