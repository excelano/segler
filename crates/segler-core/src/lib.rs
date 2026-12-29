//! Segler's core: the DocLang document model, its parser and serializer,
//! validation, and the `.dclx` archive format.
//!
//! Nothing here draws a window or prints to a terminal. The desktop
//! application and the command-line tool are both renderers over this crate,
//! and anything that is not pixels or text on a terminal belongs here.
//!
//! The specification at <https://github.com/doclang-project/doclang> is the
//! authority on the format. This crate implements it and does not restate it;
//! where a doc comment cites a rule, the rule is the spec's.
//!
//! Author: David M. Anderson
//! Built with AI assistance (Claude, Anthropic)

#![forbid(unsafe_code)]

pub mod archive;
pub mod blocks;
pub mod doclang;
pub mod inline;
pub mod otsl;
mod replace;
pub mod session;
pub mod summary;
pub mod tree;
pub mod validate;
pub mod whitespace;

/// The DocLang namespace. Documents may omit it, and the spec's own validator
/// has a switch for injecting it, so a missing namespace is not an error here.
pub const NAMESPACE: &str = "https://www.doclang.ai/ns/v0";

/// The newest specification version this crate implements, in the
/// `MAJOR.MINOR` form the `version` attribute of the root element has. A
/// document that declares no version, or one not known here, is checked
/// against it.
pub const SPEC_VERSION: &str = "0.12";

/// The earlier versions a document may declare and be checked against. Every
/// 0.x minor may change the rules, so each is its own set.
pub const EARLIER_VERSIONS: &[&str] = &["0.9", "0.10", "0.11"];

/// Two versions whose schemas differ in nothing but the version they name,
/// so that one set of rules here serves both.
pub const SAME_SCHEMA: (&str, &str) = ("0.9", "0.10");
