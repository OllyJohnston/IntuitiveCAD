//! Exact solids, worked out on a thread of their own so that the view never waits for them.
//!
//! Only plain data crosses between that and the rest: no solid ever leaves the worker, or the helpers
//! that it waits for.

mod blending;
mod clashes;
mod cutting;
mod distance;
mod drawn;
mod even_sides;
mod holes;
mod hollow;
pub mod modeler;
mod parts;
pub mod project_file;
pub mod protocol;
mod raised;
mod remake;
mod round_ends;
mod roundings;
mod shape;
mod spares;
mod standing;
mod steps;
mod tessellator;
mod timeline;
mod together;
pub mod worker;
