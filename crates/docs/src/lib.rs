//! Quotes and invoices on paper.
//!
//! [`render`] lays out a [`DocData`] with Typst, after the company's own
//! quote form, and returns a PDF or one SVG per page for the preview. The
//! same layout makes both, so the preview is what gets saved.
//!
//! [`logo::extract`] pulls the logo picture out of an uploaded PDF, so a
//! re-made document keeps it.

mod layout;
pub mod logo;

pub use layout::{render, Output, Rendered};
