//! The opcode registry: which code runs each script command.
//!
//! A [`Registry`] maps opcodes to executors over a world type `W` (the
//! game state). Providers fill it at startup in a fixed order (vanilla
//! commands, then the script extender's, then plugin sets); registering an
//! opcode twice is an error that names both providers, so two command sets
//! can never silently fight over a number.
//!
//! [`Dispatcher`] is the [`Host`] the VM talks to. A command nobody has
//! registered does not stop the script: it is noted once per opcode,
//! returns 0 and the script carries on, which is what the original game
//! does when a mod calls a command from a plugin that is not installed.
//! The noted opcodes are the to-do list for command coverage.

use crate::vm::{CallSite, Host};
use fnv_esm::FormId;
use std::collections::{BTreeMap, HashMap};
use std::fmt;

/// Runs one command against the world; `None` means the command failed,
/// which stops the calling script.
pub type Executor<W> = fn(&mut W, &CallSite<'_>) -> Option<f64>;

struct Entry<W> {
    provider: &'static str,
    run: Executor<W>,
}

/// Two providers claimed the same opcode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub opcode: u16,
    pub existing: &'static str,
    pub new: &'static str,
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "opcode 0x{:04X} is registered by both '{}' and '{}'",
            self.opcode, self.existing, self.new
        )
    }
}

impl std::error::Error for Conflict {}

pub struct Registry<W> {
    entries: HashMap<u16, Entry<W>>,
}

impl<W> Default for Registry<W> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }
}

impl<W> Registry<W> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register `run` for `opcode` on behalf of `provider`.
    pub fn register(
        &mut self,
        provider: &'static str,
        opcode: u16,
        run: Executor<W>,
    ) -> Result<(), Conflict> {
        match self.entries.get(&opcode) {
            Some(e) => Err(Conflict {
                opcode,
                existing: e.provider,
                new: provider,
            }),
            None => {
                self.entries.insert(opcode, Entry { provider, run });
                Ok(())
            }
        }
    }

    pub fn is_registered(&self, opcode: u16) -> bool {
        self.entries.contains_key(&opcode)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// What a world must answer itself, besides running commands.
pub trait Variables {
    /// Variable `index` of the running script instance.
    fn local(&mut self, index: u32) -> Option<f64>;
    /// Assign it; false if it does not exist.
    fn set_local(&mut self, index: u32, value: f64) -> bool;
    /// Value of a global variable.
    fn global(&mut self, global: FormId) -> Option<f64>;
    /// Assign a global; false if it does not exist.
    fn set_global(&mut self, global: FormId, value: f32) -> bool;
    /// Variable `index` of the script attached to `owner`.
    fn variable(&mut self, owner: FormId, index: u16) -> Option<f64>;
    /// Assign such a variable; false if the owner has no script variables.
    fn set_variable(&mut self, owner: FormId, index: u16, value: f64) -> bool;
    /// The number a form stands for when used as a value.
    fn form_value(&mut self, form: FormId) -> f64;
}

/// The VM's host: a world plus the registry of commands that act on it.
pub struct Dispatcher<'a, W> {
    pub world: &'a mut W,
    pub registry: &'a Registry<W>,
    /// Opcodes called without an executor, with how often.
    pub missing: &'a mut BTreeMap<u16, u64>,
}

impl<W: Variables> Host for Dispatcher<'_, W> {
    fn local(&mut self, index: u32) -> Option<f64> {
        self.world.local(index)
    }
    fn set_local(&mut self, index: u32, value: f64) -> bool {
        self.world.set_local(index, value)
    }
    fn global(&mut self, global: FormId) -> Option<f64> {
        self.world.global(global)
    }
    fn set_global(&mut self, global: FormId, value: f32) -> bool {
        self.world.set_global(global, value)
    }
    fn variable(&mut self, owner: FormId, index: u16) -> Option<f64> {
        self.world.variable(owner, index)
    }
    fn set_variable(&mut self, owner: FormId, index: u16, value: f64) -> bool {
        self.world.set_variable(owner, index, value)
    }
    fn form_value(&mut self, form: FormId) -> f64 {
        self.world.form_value(form)
    }
    fn call(&mut self, call: &CallSite<'_>) -> Option<f64> {
        match self.registry.entries.get(&call.opcode) {
            Some(e) => (e.run)(self.world, call),
            None => {
                *self.missing.entry(call.opcode).or_default() += 1;
                Some(0.0)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::{Arg, Value};
    use crate::expr::{Expr, Stmt, Token};
    use crate::program::{Block, Program};
    use crate::vm::{Locals, Machine, Outcome, RunError};
    use fnv_esm::script::{EmbeddedScript, LocalVar, ScriptHeader};

    /// A world with a stage number and a log of what ran.
    #[derive(Default)]
    struct World {
        locals: Locals,
        stage: f64,
        log: Vec<&'static str>,
    }

    impl Variables for World {
        fn local(&mut self, index: u32) -> Option<f64> {
            self.locals.get(index)
        }
        fn set_local(&mut self, index: u32, value: f64) -> bool {
            self.locals.set(index, value)
        }
        fn global(&mut self, _: FormId) -> Option<f64> {
            None
        }
        fn set_global(&mut self, _: FormId, _: f32) -> bool {
            false
        }
        fn variable(&mut self, _: FormId, _: u16) -> Option<f64> {
            None
        }
        fn set_variable(&mut self, _: FormId, _: u16, _: f64) -> bool {
            false
        }
        fn form_value(&mut self, f: FormId) -> f64 {
            f.0 as f64
        }
    }

    fn set_stage(w: &mut World, call: &CallSite<'_>) -> Option<f64> {
        match call.args.first() {
            Some(Arg::Value(Value::Int(i))) => {
                w.stage = *i as f64;
                w.log.push("set_stage");
                Some(0.0)
            }
            _ => None,
        }
    }

    fn get_stage(w: &mut World, _: &CallSite<'_>) -> Option<f64> {
        w.log.push("get_stage");
        Some(w.stage)
    }

    const SET_STAGE: u16 = 0x1027;
    const GET_STAGE: u16 = 0x103A;

    fn registry() -> Registry<World> {
        let mut r = Registry::new();
        r.register("vanilla", SET_STAGE, set_stage).unwrap();
        r.register("vanilla", GET_STAGE, get_stage).unwrap();
        r
    }

    fn call(opcode: u16, arg: Option<i32>) -> Stmt {
        Stmt::Call {
            on: None,
            opcode,
            args: arg.map(|a| Arg::Value(Value::Int(a))).into_iter().collect(),
        }
    }

    fn script() -> EmbeddedScript {
        EmbeddedScript {
            header: ScriptHeader::parse(&[0; 20]).unwrap(),
            bytecode: Vec::new(),
            source: None,
            locals: vec![LocalVar {
                index: 1,
                is_integer: true,
                name: "seen".into(),
            }],
            refs: Vec::new(),
        }
    }

    #[test]
    fn duplicate_opcodes_name_both_providers() {
        let mut r = registry();
        let e = r.register("JIP LN", SET_STAGE, set_stage).unwrap_err();
        assert_eq!(
            (e.existing, e.new, e.opcode),
            ("vanilla", "JIP LN", SET_STAGE)
        );
        assert!(e.to_string().contains("0x1027"));
        assert_eq!(r.len(), 2);
    }

    #[test]
    fn blocks_run_by_type_and_unknown_commands_are_counted() {
        // begin 0: set seen to GetStage; SetStage 20; Unknown; end
        // begin 2: SetStage 99; end
        // begin 0: SetStage 30; return; SetStage 31; end
        let statements = vec![
            Stmt::Begin {
                block: 0,
                skip: 0,
                args: vec![],
            },
            Stmt::Set {
                target: Value::Local {
                    kind: b's',
                    index: 1,
                },
                expr: Expr {
                    tokens: vec![Token::Value(Value::Call(Box::new(crate::args::Call {
                        opcode: GET_STAGE,
                        on: None,
                        args: vec![],
                    })))],
                    stack_error: false,
                },
            },
            call(SET_STAGE, Some(20)),
            call(0x2345, None),
            Stmt::End,
            Stmt::Begin {
                block: 2,
                skip: 0,
                args: vec![Arg::Form(1)],
            },
            call(SET_STAGE, Some(99)),
            Stmt::End,
            Stmt::Begin {
                block: 0,
                skip: 0,
                args: vec![],
            },
            call(SET_STAGE, Some(30)),
            Stmt::Return,
            call(SET_STAGE, Some(31)),
            Stmt::End,
        ];
        // Blocks found as compile would find them.
        let program = Program {
            blocks: vec![
                Block {
                    kind: 0,
                    args: vec![],
                    body: 1..5,
                },
                Block {
                    kind: 2,
                    args: vec![Arg::Form(1)],
                    body: 6..8,
                },
                Block {
                    kind: 0,
                    args: vec![],
                    body: 9..13,
                },
            ],
            statements,
        };
        let (s, r) = (script(), registry());
        let mut world = World {
            locals: Locals::for_script(&s),
            stage: 10.0,
            ..Default::default()
        };
        let mut missing = BTreeMap::new();
        let mut host = Dispatcher {
            world: &mut world,
            registry: &r,
            missing: &mut missing,
        };
        let mut machine = Machine {
            script: &s,
            host: &mut host,
            this: None,
        };
        let outcome = program.run_blocks(0, &mut machine, &mut |_| true);
        assert_eq!(outcome, Outcome::Returned);
        assert_eq!(world.locals.get(1), Some(10.0));
        assert_eq!(
            world.stage, 30.0,
            "the type 2 block and code after return did not run"
        );
        assert_eq!(world.log, ["get_stage", "set_stage", "set_stage"]);
        assert_eq!(missing, BTreeMap::from([(0x2345, 1)]));
        assert!(program.has_block(2) && !program.has_block(7));

        // The block filter sees the arguments; a failing command halts
        // with the statement's index in the whole script.
        let mut seen = Vec::new();
        let mut host = Dispatcher {
            world: &mut world,
            registry: &r,
            missing: &mut missing,
        };
        let mut machine = Machine {
            script: &s,
            host: &mut host,
            this: None,
        };
        let outcome = program.run_blocks(2, &mut machine, &mut |args| {
            seen.push(args.to_vec());
            false
        });
        assert_eq!(
            (outcome, seen),
            (Outcome::Finished, vec![vec![Arg::Form(1)]])
        );
        let broken = Program {
            statements: vec![
                Stmt::Begin {
                    block: 0,
                    skip: 0,
                    args: vec![],
                },
                call(SET_STAGE, None),
                Stmt::End,
            ],
            blocks: vec![Block {
                kind: 0,
                args: vec![],
                body: 1..3,
            }],
        };
        assert_eq!(
            broken.run_blocks(0, &mut machine, &mut |_| true),
            Outcome::Halted {
                line: 1,
                error: RunError::CommandFailed(SET_STAGE)
            }
        );
    }
}
