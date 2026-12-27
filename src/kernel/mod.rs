//! Exact solids, worked out on a thread of their own so that the view never waits for them.
//!
//! Only plain data crosses between the threads: no solid ever leaves the worker.

mod blending;
mod cutting;
mod distance;
mod holes;
pub mod modeler;
mod parts;
mod project_file;
pub mod protocol;
mod remake;
mod shape;
mod spares;
mod steps;
mod tessellator;
mod timeline;
pub mod worker;
