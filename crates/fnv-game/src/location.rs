//! Where references are: cell, worldspace and position.
//!
//! The cell of every placed reference and the worldspace of every
//! exterior cell are noted while the load order is read; positions come
//! from the reference's record on first use.
//!
//! Rules kept from the original:
//!
//! * `GetDistance target`: the straight-line distance between the two
//!   positions. If either reference is in an interior, both must be in
//!   that same cell; otherwise both must be in the same worldspace. When
//!   that fails the answer is the largest float (`f32::MAX`), not an
//!   error. A deleted target also gives `f32::MAX`; a disabled one is
//!   measured normally.
//! * `GetInSameCell ref`: both have a cell and it is the same one.
//! * `GetInWorldspace world`: the reference's cell is in that worldspace.
//! * `GetInCell cell`: compares EditorIDs, not cells. It is true when the
//!   EditorID of the reference's cell starts with the EditorID of `cell`
//!   (ignoring case), so `GetInCell Vault21` is true anywhere in
//!   `Vault21a`, `Vault21b`, …
//!
//! The player's reference has no cell until the player is placed in the
//! world. References do not move yet (`MoveTo`, `SetPos`), and the
//! original's one-entry `GetInCell` cache is not reproduced.

use crate::Game;
use fnv_esm::GlobalFormId;

impl Game<'_> {
    /// The cell a reference is in.
    pub fn cell_of(&mut self, id: GlobalFormId) -> Option<GlobalFormId> {
        self.reference(id)?.cell
    }

    /// The worldspace a cell belongs to; `None` for an interior.
    pub fn worldspace_of(&self, cell: GlobalFormId) -> Option<GlobalFormId> {
        self.cell_worlds.get(&cell).copied()
    }

    /// `GetDistance`: from `from` to `to`. `None` if either is not a
    /// reference.
    pub fn distance(&mut self, from: GlobalFormId, to: GlobalFormId) -> Option<f32> {
        let a = self.reference(from)?.clone();
        let b = self.reference(to)?.clone();
        if b.deleted {
            return Some(f32::MAX);
        }
        let worlds = (
            a.cell.and_then(|c| self.worldspace_of(c)),
            b.cell.and_then(|c| self.worldspace_of(c)),
        );
        let interior = |cell: Option<GlobalFormId>, world: Option<GlobalFormId>| {
            cell.is_some() && world.is_none()
        };
        let comparable = if a.cell.is_some()
            && b.cell.is_some()
            && (interior(a.cell, worlds.0) || interior(b.cell, worlds.1))
        {
            a.cell == b.cell
        } else {
            worlds.0.is_some() && worlds.0 == worlds.1
        };
        if !comparable {
            return Some(f32::MAX);
        }
        let d: [f32; 3] = std::array::from_fn(|i| a.position[i] - b.position[i]);
        Some((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt())
    }

    /// `GetInSameCell`.
    pub fn in_same_cell(&mut self, a: GlobalFormId, b: GlobalFormId) -> bool {
        match (self.cell_of(a), self.cell_of(b)) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }

    /// `GetInWorldspace`.
    pub fn in_worldspace(&mut self, id: GlobalFormId, world: GlobalFormId) -> bool {
        self.cell_of(id).and_then(|c| self.worldspace_of(c)) == Some(world)
    }

    /// `GetInCell`: whether the EditorID of the reference's cell starts
    /// with the EditorID of `cell`.
    pub fn in_cell(&mut self, id: GlobalFormId, cell: GlobalFormId) -> bool {
        let Some(own) = self.cell_of(id) else {
            return false;
        };
        let (Some(own), Some(prefix)) = (self.editor_id(own), self.editor_id(cell)) else {
            return false;
        };
        own.len() >= prefix.len()
            && own.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
    }

    /// A form's EditorID. Forms without one compare as the empty name.
    fn editor_id(&self, id: GlobalFormId) -> Option<String> {
        let (_, rec) = self.lo.get(id).ok()??;
        let subs = rec.subrecords().ok()?;
        Some(
            subs.iter()
                .find(|s| &s.sig.0 == b"EDID")
                .map(|s| s.as_zstring())
                .unwrap_or_default(),
        )
    }
}
