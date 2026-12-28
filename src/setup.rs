//! What is kept with a project besides the model itself.

use serde::{Deserialize, Serialize};

use crate::cut_list::stock::Cuts;
use crate::workspace::Workspace;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    pub sheet: Workspace,
    pub cuts: Cuts,
    /// Whether to say how far above the floor things are that something else holds up.
    pub show_heights: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            sheet: Workspace::default(),
            cuts: Cuts::default(),
            show_heights: true,
        }
    }
}
