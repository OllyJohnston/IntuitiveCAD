//! What is kept with a project besides the model itself.

use serde::{Deserialize, Serialize};

use crate::cut_list::stock::Cuts;
use crate::workspace::Workspace;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    pub sheet: Workspace,
    pub cuts: Cuts,
}
