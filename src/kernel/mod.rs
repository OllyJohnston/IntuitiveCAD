//! Exact solids, worked out on a thread of their own so that the view never waits for them.
//!
//! Only plain data crosses between the threads: no solid ever leaves the worker.

mod distance;
pub mod modeler;
pub mod protocol;
mod shape;
mod steps;
mod stretch;
mod tessellator;
mod timeline;
pub mod worker;
