//! What the app knows of the kernel's bodies: how to draw them, and how they stand.

use std::mem;

use crate::kernel::protocol::{BodyId, KernelResult, Tried, Updated};
use crate::viewport::changes::Change;
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::mesh::Mesh;

/// Lists with one entry for each body, all in the same order. `G` is a mesh uploaded for drawing.
#[derive(Debug)]
pub struct Bodies<G> {
    ids: Vec<BodyId>,
    meshes: Vec<Mesh>,
    contacts: Vec<FloorContact>,
    uploads: Vec<G>,
    /// What the kernel has, for a body that is shown some other way.
    settled: Vec<Option<Settled>>,
    /// Which of all the looks so far each body has, to tell when it has changed.
    looks: Vec<u64>,
    /// How many there have been.
    look_count: u64,
}

#[derive(Debug)]
struct Settled {
    mesh: Mesh,
    contact: FloorContact,
    /// What the body as shown has had done to it since.
    changes: Vec<Change>,
}

impl Settled {
    /// The body after some changes, unless nothing is left of it.
    fn after(&self, changes: &[Change]) -> Option<(Mesh, FloorContact)> {
        let Some((first, rest)) = changes.split_first() else {
            return Some((self.mesh.clone(), self.contact.clone()));
        };
        let changed = first.apply(&self.mesh, &self.contact)?;
        rest.iter().try_fold(changed, |(mesh, contact), change| {
            change.apply(&mesh, &contact)
        })
    }
}

impl<G> Default for Bodies<G> {
    fn default() -> Self {
        Self {
            ids: Vec::new(),
            meshes: Vec::new(),
            contacts: Vec::new(),
            uploads: Vec::new(),
            settled: Vec::new(),
            looks: Vec::new(),
            look_count: 0,
        }
    }
}

impl<G> Bodies<G> {
    pub fn meshes(&self) -> &[Mesh] {
        &self.meshes
    }

    pub fn contacts(&self) -> &[FloorContact] {
        &self.contacts
    }

    /// A body as it is shown, and how it stands.
    pub fn shown(&self, index: usize) -> (&Mesh, &FloorContact) {
        (&self.meshes[index], &self.contacts[index])
    }

    pub fn uploads(&self) -> &[G] {
        &self.uploads
    }

    /// A body as the kernel last said it was, if it is shown some other way.
    pub fn settled(&self, index: usize) -> Option<&Mesh> {
        self.settled[index].as_ref().map(|settled| &settled.mesh)
    }

    /// A body as the kernel last said it was, and how it stood then.
    pub fn standing_as_made(&self, index: usize) -> (&Mesh, &FloorContact) {
        let settled = self.settled[index].as_ref();
        settled.map_or_else(|| self.shown(index), |own| (&own.mesh, &own.contact))
    }

    /// A body as the kernel last said it was.
    pub fn as_made(&self, index: usize) -> &Mesh {
        self.settled(index).unwrap_or(&self.meshes[index])
    }

    pub fn id(&self, index: usize) -> Option<BodyId> {
        self.ids.get(index).copied()
    }

    /// Every body, and a number that is never the same for two different meshes of it.
    pub fn looks(&self) -> impl Iterator<Item = (BodyId, u64)> {
        self.ids.iter().copied().zip(self.looks.iter().copied())
    }

    fn new_look(&mut self) -> u64 {
        self.look_count += 1;
        self.look_count
    }

    pub fn index_of(&self, body: BodyId) -> Option<usize> {
        self.ids.iter().position(|&id| id == body)
    }

    /// All of them, oldest first, as undoing and redoing can shuffle them.
    pub fn in_order_made(&self) -> impl Iterator<Item = BodyId> {
        let mut ids = self.ids.clone();
        ids.sort_unstable_by_key(|body| body.0);
        ids.into_iter()
    }

    /// Shows a body as it will be after these changes, until the kernel says something new.
    pub fn show_changed(
        &mut self,
        body: BodyId,
        changes: Vec<Change>,
        upload: impl FnOnce(&Mesh) -> G,
    ) {
        let Some(index) = self.index_of(body) else {
            return;
        };
        let shown = self.settled[index].as_ref();
        if shown.map_or(&[][..], |settled| &settled.changes) == changes {
            return;
        }
        let settled = self.settled[index].get_or_insert_with(|| Settled {
            mesh: self.meshes[index].clone(),
            contact: self.contacts[index].clone(),
            changes: Vec::new(),
        });
        let Some((mesh, contact)) = settled.after(&changes) else {
            return;
        };
        settled.changes = changes;
        self.uploads[index] = upload(&mesh);
        self.contacts[index] = contact;
        self.meshes[index] = mesh;
        self.looks[index] = self.new_look();
    }

    /// Shows a body as the kernel has worked out that an edit would make it, which is what these
    /// changes come to if they can be told in such words.
    pub fn show_tried(
        &mut self,
        body: BodyId,
        changes: Vec<Change>,
        Tried { mesh, contact, .. }: Tried,
        upload: impl FnOnce(&Mesh) -> G,
    ) {
        let Some(index) = self.index_of(body) else {
            return;
        };
        self.uploads[index] = upload(&mesh);
        let shown_mesh = mem::replace(&mut self.meshes[index], mesh);
        let shown_contact = mem::replace(&mut self.contacts[index], contact);
        let settled = self.settled[index].get_or_insert(Settled {
            mesh: shown_mesh,
            contact: shown_contact,
            changes: Vec::new(),
        });
        settled.changes = changes;
        self.looks[index] = self.new_look();
    }

    /// Counts a body as being the way it is shown, as the kernel is about to say that it is.
    pub fn accept(&mut self, body: BodyId) {
        if let Some(index) = self.index_of(body) {
            self.settled[index] = None;
        }
    }

    /// Shows a body the way that the kernel last said it was.
    pub fn restore(&mut self, body: BodyId, upload: impl FnOnce(&Mesh) -> G) {
        if let Some(index) = self.index_of(body)
            && let Some(settled) = self.settled[index].take()
        {
            self.uploads[index] = upload(&settled.mesh);
            self.meshes[index] = settled.mesh;
            self.contacts[index] = settled.contact;
            self.looks[index] = self.new_look();
        }
    }

    /// Takes in what the kernel has done.
    pub fn apply(&mut self, result: KernelResult, upload: impl Fn(&Mesh) -> G) {
        match result {
            KernelResult::MeshUpdate {
                body,
                mesh,
                contact,
                consumed,
            } => {
                consumed.into_iter().for_each(|body| self.remove(body));
                self.insert(body, *mesh, contact, upload);
            }
            KernelResult::Rebuilt { updated, removed } => {
                removed.into_iter().for_each(|body| self.remove(body));
                for Updated {
                    body,
                    mesh,
                    contact,
                } in updated
                {
                    self.insert(body, mesh, contact, &upload);
                }
            }
            KernelResult::ProjectOpened { bodies, .. } => {
                *self = Self {
                    look_count: self.look_count,
                    ..Self::default()
                };
                for body in bodies {
                    self.insert(body.body, body.mesh, body.contact, &upload);
                }
            }
            KernelResult::ProjectGone { .. } => log::warn!("Project is no longer there"),
            KernelResult::ProjectSaved { path, .. } => log::info!(path:?; "Project saved"),
            KernelResult::ExportComplete { path } => log::info!(path:?; "Export complete"),
            KernelResult::BodyDeleted { body } => self.remove(body),
            KernelResult::PartRefused { reason, .. } => {
                log::warn!(reason; "Part cannot be changed")
            }
            KernelResult::Tried(_)
            | KernelResult::FitChecked { .. }
            | KernelResult::CutChecked(_)
            | KernelResult::BoardsFound(..)
            | KernelResult::HoleFound(..)
            | KernelResult::HollowChecked { .. }
            | KernelResult::Spare(_) => {}
            KernelResult::KernelError {
                command, message, ..
            } => {
                log::warn!(command, message; "Kernel command failed");
            }
        }
    }

    fn insert(
        &mut self,
        body: BodyId,
        mesh: Mesh,
        contact: FloorContact,
        upload: impl FnOnce(&Mesh) -> G,
    ) {
        let uploaded = upload(&mesh);
        let look = self.new_look();
        if let Some(index) = self.index_of(body) {
            self.meshes[index] = mesh;
            self.contacts[index] = contact;
            self.uploads[index] = uploaded;
            self.settled[index] = None;
            self.looks[index] = look;
        } else {
            self.ids.push(body);
            self.meshes.push(mesh);
            self.contacts.push(contact);
            self.uploads.push(uploaded);
            self.settled.push(None);
            self.looks.push(look);
        }
    }

    fn remove(&mut self, body: BodyId) {
        if let Some(index) = self.index_of(body) {
            self.ids.remove(index);
            self.meshes.remove(index);
            self.contacts.remove(index);
            self.uploads.remove(index);
            self.settled.remove(index);
            self.looks.remove(index);
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::{DVec3, Vec3};

    use super::*;

    fn update(body: u32, size: f32, consumed: Option<u32>) -> KernelResult {
        let mut mesh = Mesh::default();
        mesh.push_box(Vec3::ZERO, Vec3::splat(size), Vec3::ONE);
        KernelResult::MeshUpdate {
            body: BodyId(body),
            contact: FloorContact::of(&mesh).expect("not empty"),
            mesh: mesh.into(),
            consumed: consumed.map(BodyId).into_iter().collect(),
        }
    }

    /// Applies results, uploading each mesh as the height of its body.
    fn bodies(results: impl IntoIterator<Item = KernelResult>) -> Bodies<f32> {
        let mut bodies = Bodies::default();
        for result in results {
            bodies.apply(result, |mesh| {
                mesh.vertices[4].position.z.max(mesh.vertices[2].position.z)
            });
        }
        bodies
    }

    /// Every body's number and height, once all the lists agree on them.
    fn listed(bodies: &Bodies<f32>) -> Vec<(u32, f32)> {
        let count = bodies.ids.len();
        assert_eq!(bodies.meshes.len(), count);
        assert_eq!(bodies.contacts.len(), count);
        assert_eq!(bodies.uploads.len(), count);
        assert_eq!(bodies.settled.len(), count);
        (0..count)
            .map(|index| {
                let height = bodies.uploads[index];
                assert_eq!(bodies.contacts[index].bounds[1].z, f64::from(height));
                let BodyId(id) = bodies.ids[index];
                assert_eq!(bodies.index_of(BodyId(id)), Some(index));
                (id, height)
            })
            .collect()
    }

    #[test]
    fn a_changed_body_takes_the_place_of_what_it_was() {
        let bodies = bodies([
            update(7, 10.0, None),
            update(3, 20.0, None),
            update(7, 30.0, None),
        ]);
        assert_eq!(listed(&bodies), [(7, 30.0), (3, 20.0)]);
    }

    #[test]
    fn a_body_that_was_used_up_goes_as_the_new_one_comes() {
        let bodies = bodies([
            update(1, 10.0, None),
            update(2, 20.0, None),
            update(3, 30.0, None),
            update(3, 40.0, Some(1)),
        ]);
        assert_eq!(listed(&bodies), [(2, 20.0), (3, 40.0)]);
        assert_eq!(bodies.index_of(BodyId(1)), None);
    }

    #[test]
    fn a_deleted_body_goes() {
        let bodies = bodies([
            update(1, 10.0, None),
            update(2, 20.0, None),
            KernelResult::BodyDeleted { body: BodyId(1) },
        ]);
        assert_eq!(listed(&bodies), [(2, 20.0)]);
    }

    fn up(height: f64) -> Vec<Change> {
        vec![Change::Move(DVec3::Z * height)]
    }

    #[test]
    fn changes_not_yet_answered_are_shown_one_on_top_of_the_other() {
        let mut bodies = bodies([update(1, 10.0, None)]);
        let mut changes = up(5.0);
        changes.push(Change::Scale(3.0));
        changes.extend(up(2.0));
        bodies.show_changed(BodyId(1), changes, |mesh| mesh.vertices[2].position.z);
        assert_eq!(listed(&bodies), [(1, 37.0)]);
        assert_eq!(bodies.contacts()[0].bounds[0].z, 7.0);
        // One that leaves nothing to draw is not shown.
        let nothing = vec![Change::Scale(0.0)];
        bodies.show_changed(BodyId(1), nothing, |_| 37.0);
        assert_eq!(bodies.meshes()[0].vertices.len(), 24);
    }

    #[test]
    fn a_shifted_body_is_shown_elsewhere_until_the_kernel_answers() {
        let mut bodies = bodies([update(1, 10.0, None), update(2, 20.0, None)]);
        let mut shift = |height: f64| {
            let changes = if height == 0.0 { vec![] } else { up(height) };
            bodies.show_changed(BodyId(2), changes, |mesh| mesh.vertices[2].position.z);
            listed(&bodies)
        };
        // Each shift counts from where the kernel has it, rather than from the last.
        assert_eq!(shift(5.0), [(1, 10.0), (2, 25.0)]);
        assert_eq!(shift(7.5), [(1, 10.0), (2, 27.5)]);
        assert_eq!(shift(0.0), [(1, 10.0), (2, 20.0)]);
        shift(9.0);
        bodies.apply(update(2, 30.0, None), |_| 30.0);
        assert_eq!(listed(&bodies), [(1, 10.0), (2, 30.0)]);
        bodies.show_changed(BodyId(2), up(1.0), |_| 31.0);
        assert_eq!(listed(&bodies), [(1, 10.0), (2, 31.0)]);
        bodies.show_changed(BodyId(9), up(1.0), |_| unreachable!("no such body"));
    }

    #[test]
    fn a_body_is_shown_as_it_was_tried_until_that_is_kept_or_put_back() {
        let tried = |size| {
            let KernelResult::MeshUpdate { mesh, contact, .. } = update(1, size, None) else {
                unreachable!("a mesh");
            };
            Tried {
                mesh: *mesh,
                contact,
                others: Vec::new(),
                clashes: Vec::new(),
            }
        };
        let height = |mesh: &Mesh| mesh.vertices[2].position.z;
        let mut bodies = bodies([update(1, 10.0, None)]);
        bodies.show_tried(BodyId(1), vec![], tried(20.0), height);
        bodies.show_tried(BodyId(1), vec![], tried(30.0), height);
        // There is nothing else to show it by, and that must not bring back what it was.
        bodies.show_changed(BodyId(1), vec![], |_| unreachable!("nothing changed"));
        assert_eq!(listed(&bodies), [(1, 30.0)]);
        assert_eq!(height(bodies.as_made(0)), 10.0);
        let (made, contact) = bodies.standing_as_made(0);
        assert_eq!((height(made), contact.bounds[1].z), (10.0, 10.0));
        bodies.restore(BodyId(1), height);
        assert_eq!(listed(&bodies), [(1, 10.0)]);

        bodies.show_tried(BodyId(1), up(5.0), tried(40.0), height);
        bodies.show_changed(BodyId(1), up(5.0), |_| unreachable!("that is shown"));
        bodies.show_changed(BodyId(1), vec![], height);
        assert_eq!(listed(&bodies), [(1, 10.0)]);

        bodies.show_tried(BodyId(1), vec![], tried(20.0), height);
        bodies.accept(BodyId(1));
        bodies.restore(BodyId(1), |_| unreachable!("that is how it is"));
        bodies.show_changed(BodyId(1), up(5.0), height);
        assert_eq!(listed(&bodies), [(1, 25.0)]);
    }

    #[test]
    fn a_rebuilt_model_changes_only_the_bodies_that_it_names() {
        let mut bodies = bodies([
            update(1, 10.0, None),
            update(2, 20.0, None),
            update(3, 30.0, None),
        ]);
        bodies.show_changed(BodyId(3), up(1.0), |_| 31.0);
        let updated = [(3, 40.0), (4, 50.0)].map(|(body, size)| {
            let KernelResult::MeshUpdate { mesh, contact, .. } = update(body, size, None) else {
                unreachable!("a mesh");
            };
            Updated {
                body: BodyId(body),
                mesh: *mesh,
                contact,
            }
        });
        let rebuilt = KernelResult::Rebuilt {
            updated: updated.into(),
            removed: vec![BodyId(1)],
        };
        bodies.apply(rebuilt, |mesh| mesh.vertices[2].position.z);
        assert_eq!(listed(&bodies), [(2, 20.0), (3, 40.0), (4, 50.0)]);
        bodies.show_changed(BodyId(3), up(1.0), |mesh| mesh.vertices[2].position.z);
        assert_eq!(
            listed(&bodies)[1],
            (3, 41.0),
            "it moves from where it is now"
        );
    }

    #[test]
    fn a_failure_changes_nothing() {
        let bodies = bodies([
            update(1, 10.0, None),
            KernelResult::KernelError {
                body: Some(BodyId(1)),
                command: "FilletEdges",
                message: "That edge is no longer there.".into(),
            },
        ]);
        assert_eq!(listed(&bodies), [(1, 10.0)]);
    }
}
