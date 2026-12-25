//! 3D viewport: scene rendering beneath the egui overlay.

pub mod axes;
pub mod blends;
pub mod box_edges;
pub mod camera;
pub mod changes;
pub mod corners;
pub mod cuts;
pub mod faces;
pub mod finish;
pub mod floor_contact;
pub mod focus;
pub mod frame;
pub mod guide_renderer;
pub mod guides;
pub mod handles;
pub mod joins;
pub mod landing;
pub mod landmarks;
pub mod mesh;
pub mod navigation;
pub mod outline;
pub mod picking;
pub mod renderer;
pub mod rings;
pub mod rotation;
pub mod round;
pub mod sheet;
pub mod sizes;
pub mod stretch;
pub mod surroundings;
pub mod targets;
#[cfg(test)]
pub mod test_scene;
pub mod timber;
pub mod triangle_tree;
pub mod wedge;
