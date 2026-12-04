//! The game running beside the picture.
//!
//! When the game's executable is found (its command tables are needed to
//! read scripts), the viewer starts the game state ([`fnv_game::Game`])
//! on the same load order and keeps the two in step: the cells the
//! traveller has loaded are the cells whose scripts run, every frame
//! ticks the scripts, and using a door goes through the game's
//! activation, so a locked door stays shut and a scripted one does what
//! its script says.
//!
//! The game borrows the load order and the tables for as long as it
//! lives, and here that is until the viewer exits, so both are kept for
//! the rest of the process.

use fnv_esm::GlobalFormId;
use fnv_game::events::Event;
use fnv_game::{Game, PLAYER_REF};
use fnv_script::ExeTables;
use fnv_stream::world::GameWorld;
use std::path::Path;
use std::sync::Arc;

/// What using a door came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoorUse {
    /// The door does its own thing: the traveller goes through.
    Through,
    Locked,
    /// Its script took the activation and did not let it go ahead.
    LeftToScript,
}

pub struct Sim {
    game: Game<'static>,
    /// The cells the game was last told are loaded.
    cells: Vec<GlobalFormId>,
    /// Doors scripts opened (true) or closed since last taken.
    swings: Vec<(GlobalFormId, bool)>,
}

impl Sim {
    /// Start the game on `world`'s load order with the command tables of
    /// the executable at `exe`.
    pub fn start(world: &Arc<GameWorld>, exe: &Path) -> Result<Sim, String> {
        let bytes = std::fs::read(exe).map_err(|e| format!("{}: {e}", exe.display()))?;
        let tables = ExeTables::from_exe(&bytes).map_err(|e| format!("{}: {e}", exe.display()))?;
        // Kept until the process ends (see the module text).
        let tables: &'static ExeTables = Box::leak(Box::new(tables));
        let world: &'static GameWorld = Box::leak(Box::new(world.clone()));
        let game = Game::new(world.load_order(), tables).map_err(|e| e.to_string())?;
        Ok(Sim {
            game,
            cells: Vec::new(),
            swings: Vec::new(),
        })
    }

    /// One frame of `seconds`: `loaded` are the cells whose scripts run.
    /// Returns how many scripts ran.
    pub fn frame(&mut self, loaded: &[GlobalFormId], seconds: f32) -> usize {
        if self.cells != loaded {
            self.cells.clear();
            self.cells.extend_from_slice(loaded);
            self.game.set_loaded_cells(loaded);
        }
        let ran = self.game.tick(seconds);
        // Doors scripts open or close swing; nothing shows messages or
        // plays sounds yet.
        for event in self.game.drain_events() {
            if let Event::OpenStateChanged { target, open } = event {
                self.swings.push((target, open));
            }
        }
        ran
    }

    /// Doors scripts opened (true) or closed since this was last asked,
    /// oldest first.
    pub fn take_swings(&mut self) -> std::vec::Drain<'_, (GlobalFormId, bool)> {
        self.swings.drain(..)
    }

    /// The player uses `door`.
    pub fn use_door(&mut self, door: GlobalFormId) -> DoorUse {
        let went = self.game.activate(door, PLAYER_REF);
        let locked = self
            .game
            .drain_events()
            .any(|e| matches!(e, Event::Locked { .. }));
        match (went, locked) {
            (true, _) => DoorUse::Through,
            (false, true) => DoorUse::Locked,
            (false, false) => DoorUse::LeftToScript,
        }
    }

    /// Whether the game has `reference` disabled now (following enable
    /// parents); `None` if it is not a placed reference.
    pub fn is_disabled(&mut self, reference: GlobalFormId) -> Option<bool> {
        self.game.is_disabled(reference)
    }

    /// Whether the game has `door` open; `None` if it is not something
    /// that opens.
    pub fn is_open(&mut self, door: GlobalFormId) -> Option<bool> {
        match self.game.open_state(door) {
            fnv_game::references::OpenState::None => None,
            state => Some(state == fnv_game::references::OpenState::Open),
        }
    }

    /// Scripted references in the loaded cells.
    pub fn scripted(&self) -> usize {
        self.game.active_reference_count()
    }

    /// Scripts stopped by an error since the start.
    pub fn halts(&self) -> u64 {
        self.game.halts.values().sum()
    }
}
