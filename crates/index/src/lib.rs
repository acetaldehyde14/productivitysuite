//! Files and search: reading spreadsheets for import, indexing the
//! folders the user picks, and hybrid keyword plus meaning search.
//!
//! The AI never gets a path. It gets document ids from search results and
//! reads a file through its id, so it can only see files the index found
//! inside folders the user chose.

pub mod chunk;
pub mod drives;
pub mod embed;
pub mod extract;
pub mod scan;
pub mod search;
pub mod sheet;

pub use drives::{list_drives, Drive};
pub use embed::{Embedder, HashEmbedder};
pub use scan::{scan_root, ScanReport};
pub use search::{search_files, search_products, FileHit};
pub use sheet::{read_workbook, SheetData};
