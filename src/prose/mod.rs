//! Source-preserving, proportional editing geometry. Both display front ends
//! use the same character ranges, advances and line break decisions as input.
pub mod markdown;
mod shape;
mod viewport;
pub use markdown::Kind;
pub use shape::{Glyph, Line, Metrics, Options, Row, SCALE};
pub use viewport::{Cache, MAX_LINE, Position, Track, View, Visible};
