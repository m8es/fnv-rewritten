//! The state of placed references that scripts change: enabled or
//! disabled, destroyed, and locks.
//!
//! A reference's state starts from its record and is read the first time
//! something asks for it, so a game with hundreds of thousands of placed
//! references only tracks the ones scripts touch.
//!
//! Rules kept from the original:
//!
//! * A reference with an enable parent follows the parent (inverted if it
//!   is marked "opposite"); `Enable` and `Disable` on it are ignored.
//! * The original queues `Enable`/`Disable` and applies them after the
//!   scripts of the frame, but `GetDisabled` already answers with the
//!   queued state, so here the change is immediate.
//! * A lock from the record starts locked. `Lock` creates one if needed,
//!   changes the level only when given a non-zero level (one byte), and
//!   locks. `Unlock` only does something to a reference that has a lock;
//!   the level stays.
//! * `GetLocked` is 1 for a locked reference. (The original answers 2 for
//!   a lock broken by a failed force attempt; locks cannot break yet.)
//! * `GetLockLevel` is the level; a leveled lock's rise with its owner's
//!   level is not applied yet.
//!
//! The player's reference (form 0x14, placing the NPC 0x7) has no record;
//! it always exists.
//!
//! * Open state: doors, containers, terminals and activators are open or
//!   closed; a reference starts open when its record's `XACT` has the open
//!   flag (4). `GetOpenState` is 1 open, 3 closed, 0 for anything else (2
//!   and 4, opening and closing, need the animations to take time).
//!   `SetOpenState flag` opens (non-zero) or closes; the original also
//!   activates the reference when it was not already in that state and
//!   plays the open or close sequence, which is not done here yet. In the
//!   shipped masters the 255 references placed open have `XACT` 13 (open
//!   by default, open, use default), so the open flag alone decides.
//!
//! Terminals, which the original treats as lockable without lock data, are
//! not handled yet.

use crate::Game;
use fnv_esm::{GlobalFormId, RecordType};
use fnv_records::Placed;

/// Whether objects of this type can be carried in an inventory.
fn is_inventory_type(kind: RecordType) -> bool {
    use RecordType::*;
    match kind {
        Armo | Book | Ingr | Ligh | Misc | Weap | Ammo | Keym | Alch | Note | Lvli | Imod
        | Chip | Ccrd | Cmny => true,
        // Types the original also counts that the shipped masters never
        // use.
        Unknown(sig) => matches!(&sig.0, b"CLOT" | b"COBJ"),
        _ => false,
    }
}

/// Longest chain of enable parents followed (guards against a cycle).
const MAX_PARENT_CHAIN: usize = 32;

/// A reference's lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lock {
    pub level: u8,
    pub locked: bool,
    pub key: Option<GlobalFormId>,
    pub leveled: bool,
}

/// Script-visible state of one placed reference.
#[derive(Debug, Clone, PartialEq)]
pub struct RefState {
    /// The object the reference places.
    pub base: Option<GlobalFormId>,
    /// Its own disabled flag; see [`Game::is_disabled`] for the effective
    /// state.
    disabled: bool,
    pub destroyed: bool,
    pub lock: Option<Lock>,
    /// Enable parent and whether this reference is the opposite of it.
    pub enable_parent: Option<(GlobalFormId, bool)>,
    /// The reference this one is linked to.
    pub linked: Option<GlobalFormId>,
    pub persistent: bool,
    /// The cell it is in (see [`crate::location`]).
    pub cell: Option<GlobalFormId>,
    /// World position in game units.
    pub position: [f32; 3],
    /// Rotation in radians around X, Y, Z.
    pub rotation: [f32; 3],
    /// Its winning record is a deletion.
    pub deleted: bool,
    /// A script asked for it to be removed for good (`MarkForDelete`);
    /// the world layer removes it when nothing uses it any more.
    pub marked_for_delete: bool,
    /// Who activated it last (see [`crate::activation`]).
    pub action_ref: Option<GlobalFormId>,
    /// An activation is waiting for its `OnActivate` block.
    pub(crate) activate_pending: bool,
    /// Activations skip the script and do what the object does itself.
    pub(crate) use_default: bool,
    /// Open (a door, container, terminal or activator that opens): the
    /// record's `XACT` open flag, then what scripts set.
    pub open: bool,
    /// It leads somewhere (a door with `XTEL`).
    pub teleports: bool,
}

impl RefState {
    fn player() -> Self {
        RefState {
            base: Some(crate::PLAYER_BASE),
            disabled: false,
            destroyed: false,
            lock: None,
            enable_parent: None,
            linked: None,
            persistent: true,
            cell: None,
            position: [0.0; 3],
            rotation: [0.0; 3],
            deleted: false,
            marked_for_delete: false,
            action_ref: None,
            activate_pending: false,
            use_default: false,
            open: false,
            teleports: false,
        }
    }

    fn from_record(p: &Placed, cell: Option<GlobalFormId>) -> Self {
        RefState {
            base: p.base,
            disabled: p.initially_disabled,
            destroyed: p.destroyed,
            lock: p.lock.map(|l| Lock {
                level: l.level,
                locked: true,
                key: l.key,
                leveled: l.leveled,
            }),
            enable_parent: p.enable_parent,
            linked: p.linked,
            persistent: p.persistent,
            cell,
            position: p.position,
            rotation: p.rotation,
            deleted: p.deleted,
            marked_for_delete: false,
            action_ref: None,
            activate_pending: false,
            use_default: false,
            open: p.action_flags & ACTION_OPEN != 0,
            teleports: p.teleport.is_some(),
        }
    }
}

/// The `XACT` flag of an open reference.
const ACTION_OPEN: u8 = 4;

/// What `GetOpenState` answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenState {
    /// Not something that opens (or no reference).
    None = 0,
    Open = 1,
    Opening = 2,
    Closed = 3,
    Closing = 4,
}

/// Whether objects of this type open and close.
fn opens(kind: RecordType) -> bool {
    matches!(
        kind,
        RecordType::Acti | RecordType::Term | RecordType::Cont | RecordType::Door
    )
}

impl Game<'_> {
    /// State of the placed reference `id`, read from its record on first
    /// use. `None` if `id` is not a placed reference.
    pub fn reference(&mut self, id: GlobalFormId) -> Option<&mut RefState> {
        if !self.refs.contains_key(&id) && id == crate::PLAYER_REF {
            // The player's reference is made by the engine, not a record.
            self.refs.insert(id, RefState::player());
        }
        if !self.refs.contains_key(&id) {
            let (owner, rec) = self.lo.get(id).ok()??;
            if !matches!(
                rec.record_type(),
                RecordType::Refr | RecordType::Achr | RecordType::Acre
            ) {
                return None;
            }
            // A record that does not parse is not a usable reference.
            let placed = Placed::parse(&rec, owner).ok()?;
            let cell = self.ref_cells.get(&id).copied();
            self.refs.insert(id, RefState::from_record(&placed, cell));
        }
        self.refs.get_mut(&id)
    }

    /// What `GetSelf` gives a script running on `id`: the reference, or
    /// nothing for a non-persistent reference to an inventory item (a
    /// quirk of the original; such a reference may stop existing when it
    /// is picked up).
    pub fn self_reference(&mut self, id: GlobalFormId) -> Option<GlobalFormId> {
        let state = self.reference(id)?;
        if state.persistent {
            return Some(id);
        }
        let item = match state.base.and_then(|b| self.lo.get(b).ok().flatten()) {
            Some((_, rec)) => is_inventory_type(rec.record_type()),
            None => false,
        };
        (!item).then_some(id)
    }

    /// `GetOpenState`. Opening and closing take no time yet (the door
    /// animations are the renderer's), so the answer is open or closed.
    pub fn open_state(&mut self, id: GlobalFormId) -> OpenState {
        let Some(base) = self.reference(id).and_then(|r| r.base) else {
            return OpenState::None;
        };
        let opening = self
            .lo
            .get(base)
            .ok()
            .flatten()
            .is_some_and(|(_, rec)| opens(rec.record_type()));
        match (opening, self.reference(id).is_some_and(|r| r.open)) {
            (false, _) => OpenState::None,
            (true, true) => OpenState::Open,
            (true, false) => OpenState::Closed,
        }
    }

    /// `SetOpenState`: open or close a reference that opens, reported as
    /// [`crate::events::Event::OpenStateChanged`] when that changes it.
    /// False if it does not open.
    pub fn set_open_state(&mut self, id: GlobalFormId, open: bool) -> bool {
        let was = self.open_state(id);
        if was == OpenState::None {
            return false;
        }
        if let Some(r) = self.reference(id) {
            r.open = open;
        }
        if (was == OpenState::Open) != open {
            self.emit(crate::events::Event::OpenStateChanged { target: id, open });
        }
        true
    }

    /// A door that leads nowhere opens if it was closed and closes if it
    /// was open when activated by default, as the original's door does
    /// (a door that leads somewhere takes the traveller through instead).
    pub(crate) fn swing_if_door(&mut self, id: GlobalFormId) {
        let Some(state) = self.reference(id) else {
            return;
        };
        let (base, teleports, open) = (state.base, state.teleports, state.open);
        let door = base
            .and_then(|b| self.lo.get(b).ok().flatten())
            .is_some_and(|(_, rec)| rec.record_type() == RecordType::Door);
        if door && !teleports {
            self.set_open_state(id, !open);
        }
    }

    /// Number of references whose state has been read or changed.
    pub fn reference_count(&self) -> usize {
        self.refs.len()
    }

    /// Whether the reference is disabled, following enable parents.
    /// `None` if it is not a placed reference.
    pub fn is_disabled(&mut self, id: GlobalFormId) -> Option<bool> {
        let mut state = self.reference(id)?.clone();
        let mut inverted = false;
        for _ in 0..MAX_PARENT_CHAIN {
            let Some((parent, opposite)) = state.enable_parent else {
                break;
            };
            let Some(next) = self.reference(parent) else {
                break;
            };
            inverted ^= opposite;
            state = next.clone();
        }
        Some(state.disabled ^ inverted)
    }

    /// `Enable` / `Disable`. False if `id` is not a placed reference or
    /// has an enable parent (which the original ignores with a warning).
    pub fn set_enabled(&mut self, id: GlobalFormId, enabled: bool) -> bool {
        match self.reference(id) {
            Some(r) if r.enable_parent.is_none() => {
                r.disabled = !enabled;
                true
            }
            _ => false,
        }
    }

    /// `SetDestroyed`. False if `id` is not a placed reference.
    pub fn set_destroyed(&mut self, id: GlobalFormId, destroyed: bool) -> bool {
        self.reference(id)
            .map(|r| r.destroyed = destroyed)
            .is_some()
    }

    /// `MarkForDelete`. The player cannot be marked. False if `id` is
    /// the player or not a placed reference.
    pub fn mark_for_delete(&mut self, id: GlobalFormId) -> bool {
        if id == crate::PLAYER_REF {
            return false;
        }
        self.reference(id)
            .map(|r| r.marked_for_delete = true)
            .is_some()
    }

    /// `Lock`: lock the reference, giving it a lock if it has none; a
    /// non-zero `level` (its low byte) becomes the lock's level. False if
    /// `id` is not a placed reference.
    pub fn lock(&mut self, id: GlobalFormId, level: i32) -> bool {
        let Some(r) = self.reference(id) else {
            return false;
        };
        let lock = r.lock.get_or_insert(Lock {
            level: 0,
            locked: true,
            key: None,
            leveled: false,
        });
        if level != 0 {
            lock.level = level as u8;
        }
        lock.locked = true;
        true
    }

    /// `Unlock`: unlock the reference's lock, if it has one. False if
    /// `id` is not a placed reference.
    pub fn unlock(&mut self, id: GlobalFormId) -> bool {
        let Some(r) = self.reference(id) else {
            return false;
        };
        if let Some(lock) = &mut r.lock {
            lock.locked = false;
        }
        true
    }
}
