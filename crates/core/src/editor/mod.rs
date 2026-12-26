//! The editing core: every structural change to a document goes through
//! [`core::Core`].

mod calc;
pub mod core;
pub mod find;
#[cfg(test)]
pub(crate) mod fuzz_tests;
pub mod json;
pub mod scope;
pub mod table_ops;
pub mod vim;
