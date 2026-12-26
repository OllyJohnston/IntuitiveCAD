//! Finds out which bodies are held up by the floor, straight or by way of others.

use std::collections::HashMap;

use crate::bodies::Bodies;
use crate::kernel::protocol::BodyId;
use crate::viewport::floor_contact::{FloorContact, Standing};
use crate::viewport::touch::is_together;
use crate::workspace::Workspace;

/// Two bodies, and which look of each it was that they were compared in.
type Pair = [(BodyId, u64); 2];

#[derive(Debug, Default)]
pub struct Support {
    /// How each body looked when this was last worked out.
    looks: Vec<(BodyId, u64)>,
    /// Those that are off the floor, but held up by something that is not.
    held_up: Vec<bool>,
    /// Whether any two bodies are together, so that only those that change are looked at again.
    together: HashMap<Pair, bool>,
}

impl Support {
    /// Whether each body needs no mark for how it stands: held up, within the sheet and not among
    /// those `asked_about`.
    pub fn quiet<G>(
        &self,
        bodies: &Bodies<G>,
        sheet: &Workspace,
        asked_about: &[BodyId],
    ) -> Vec<bool> {
        let is_within = |contact: &FloorContact| sheet.overhang(contact.bounds).is_none();
        let shown = bodies.contacts().iter().zip(bodies.looks());
        let shown = self.held_up.iter().zip(shown);
        let is_quiet = shown.map(|(&is_held_up, (contact, (body, _)))| {
            is_held_up && is_within(contact) && !asked_about.contains(&body)
        });
        is_quiet.collect()
    }

    pub fn follow<G>(&mut self, bodies: &Bodies<G>) {
        if bodies.looks().eq(self.looks.iter().copied()) {
            return;
        }
        self.looks = bodies.looks().collect();
        let mut together = HashMap::new();
        let mut are_together = |one: usize, other: usize| {
            let [one, other] = [one.min(other), one.max(other)];
            let pair = [one, other].map(|index| self.looks[index]);
            *together.entry(pair).or_insert_with(|| {
                let before = self.together.get(&pair).copied();
                before.unwrap_or_else(|| is_together(bodies.shown(one), bodies.shown(other)))
            })
        };
        let is_off_floor = |standing| matches!(standing, Standing::Above(_));
        let standings = bodies.contacts().iter().map(|contact| contact.standing);
        let off_floor: Vec<_> = standings.map(is_off_floor).collect();
        self.held_up = vec![false; off_floor.len()];
        let all = 0..off_floor.len();
        let mut holding: Vec<_> = all.clone().filter(|&index| !off_floor[index]).collect();
        while let Some(holder) = holding.pop() {
            for index in all.clone() {
                let is_loose = off_floor[index] && !self.held_up[index];
                if is_loose && are_together(holder, index) {
                    self.held_up[index] = true;
                    holding.push(index);
                }
            }
        }
        self.together = together;
    }
}

/// How every body stands on the floor, with nothing to draw for those that are `quiet`.
pub fn without_marks(contacts: &[FloorContact], quiet: &[bool]) -> Vec<FloorContact> {
    let contacts = contacts.iter().zip(quiet);
    let contacts = contacts.map(|(contact, is_quiet)| {
        if *is_quiet {
            FloorContact {
                outline: Vec::new(),
                corners: Vec::new(),
                ..*contact
            }
        } else {
            contact.clone()
        }
    });
    contacts.collect()
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;
    use crate::kernel::protocol::KernelResult;
    use crate::viewport::mesh::Mesh;

    fn put(bodies: &mut Bodies<()>, body: u32, min: [f32; 3], size: [f32; 3]) {
        let mut mesh = Mesh::default();
        let min = Vec3::from(min);
        mesh.push_box(min, min + Vec3::from(size), Vec3::ONE);
        let contact = FloorContact::of(&mesh).expect("not empty");
        let result = KernelResult::MeshUpdate {
            body: BodyId(body),
            mesh: Box::new(mesh),
            contact,
            consumed: Vec::new(),
        };
        bodies.apply(result, |_| ());
    }

    #[test]
    fn whatever_the_floor_carries_is_held_up_and_the_rest_floats() {
        let mut bodies = Bodies::default();
        let mut support = Support::default();
        // The top comes first, so that it is only found by way of all the others.
        put(&mut bodies, 1, [0.0, 0.0, 118.0], [200.0, 30.0, 18.0]);
        put(&mut bodies, 2, [0.0, 0.0, 18.0], [18.0, 30.0, 100.0]);
        put(&mut bodies, 3, [0.0, 0.0, 0.0], [200.0, 30.0, 18.0]);
        let shelf = |bodies: &mut _, x| put(bodies, 4, [x, 0.0, 60.0], [100.0, 30.0, 18.0]);
        shelf(&mut bodies, 18.0);
        put(&mut bodies, 5, [40.0, 5.0, 78.0], [10.0; 3]); // on the shelf
        support.follow(&bodies);
        assert_eq!(support.held_up, [true, true, false, true, true]);
        // Just missing the side, along with what stands on it.
        shelf(&mut bodies, 18.02);
        support.follow(&bodies);
        assert_eq!(support.held_up, [true, true, false, false, false]);
        shelf(&mut bodies, 18.0);
        support.follow(&bodies);
        assert_eq!(support.held_up, [true, true, false, true, true]);
        bodies.apply(KernelResult::BodyDeleted { body: BodyId(3) }, |_| ());
        support.follow(&bodies);
        assert_eq!(support.held_up, [false; 4], "nothing is on the floor");
        // One sunk into it holds things up as well.
        put(&mut bodies, 3, [0.0, 0.0, -5.0], [200.0, 30.0, 23.0]);
        support.follow(&bodies);
        assert_eq!(support.held_up, [true, true, true, true, false]);
    }

    #[test]
    fn a_body_held_up_is_quiet_unless_it_is_asked_about_or_over_the_edge() {
        let mut bodies = Bodies::default();
        let mut support = Support::default();
        put(&mut bodies, 1, [0.0; 3], [20.0; 3]);
        put(&mut bodies, 2, [0.0, 0.0, 20.0], [20.0; 3]);
        put(&mut bodies, 3, [0.0, 0.0, 40.0], [2000.0, 20.0, 20.0]);
        put(&mut bodies, 4, [90.0, 90.0, 5.0], [20.0; 3]);
        support.follow(&bodies);
        let sheet = Workspace::default();
        let quiet = |asked_about: &[u32]| {
            let asked_about: Vec<_> = asked_about.iter().map(|&body| BodyId(body)).collect();
            support.quiet(&bodies, &sheet, &asked_about)
        };
        assert_eq!(quiet(&[]), [false, true, false, false]);
        assert_eq!(quiet(&[2]), [false; 4]);
        let marked = without_marks(bodies.contacts(), &quiet(&[]));
        let has_marks = |contact: &FloorContact| !contact.outline.is_empty();
        assert_eq!(
            marked.iter().map(has_marks).collect::<Vec<_>>(),
            [true, false, true, true]
        );
    }
}
