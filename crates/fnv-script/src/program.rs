//! Scripts decoded once, ready to run.
//!
//! A [`Program`] holds a script's decoded statements and where its blocks
//! are. Object and quest scripts are made of `begin <type> … end` blocks,
//! and the engine runs the blocks whose type matches what is happening
//! (`GameMode` every frame, `OnActivate` when used, …). Result scripts
//! (quest stages, dialogue) have no blocks: the whole script runs once.
//!
//! Block type numbers index the executable's block table
//! ([`crate::ExeTables::blocks`]); [`block_type`] looks one up by name.

use crate::args::{Arg, Value};
use crate::exe::ExeTables;
use crate::expr::{decode_stmt, Expr, ExprError, Stmt, Token};
use crate::vm::{Host, Machine, Outcome};
use fnv_esm::script::{EmbeddedScript, StatementOp};
use std::ops::Range;

/// One `begin … end` block.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// Block type number.
    pub kind: u16,
    /// The block's arguments (`begin OnActivate Player`).
    pub args: Vec<Arg>,
    /// Statements inside the block, without its `begin`; includes the `end`.
    pub body: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Program {
    pub statements: Vec<Stmt>,
    pub blocks: Vec<Block>,
}

impl Program {
    /// Decode a script. Fails on bytecode that does not decode; the caller
    /// should then leave that script disabled, as the original does with
    /// scripts it cannot run.
    pub fn compile(tables: &ExeTables, script: &EmbeddedScript) -> Result<Self, ExprError> {
        let mut statements = Vec::new();
        for st in script.statements().map_err(|_| ExprError::BadFraming)? {
            if StatementOp::from_opcode(st.opcode) == Some(StatementOp::RefPrefix) {
                continue;
            }
            statements.push(decode_stmt(tables, st.opcode, st.ref_index, st.data)?);
        }
        let mut blocks = Vec::new();
        let mut open: Option<(u16, Vec<Arg>, usize)> = None;
        for (i, s) in statements.iter().enumerate() {
            match s {
                // A `begin` inside an open block closes it: blocks do not
                // nest, and a missing `end` must not swallow the next block.
                Stmt::Begin { block, args, .. } => {
                    if let Some((kind, args, start)) = open.take() {
                        blocks.push(Block {
                            kind,
                            args,
                            body: start..i,
                        });
                    }
                    open = Some((*block, args.clone(), i + 1));
                }
                Stmt::End => {
                    if let Some((kind, args, start)) = open.take() {
                        blocks.push(Block {
                            kind,
                            args,
                            body: start..i + 1,
                        });
                    }
                }
                _ => {}
            }
        }
        if let Some((kind, args, start)) = open {
            blocks.push(Block {
                kind,
                args,
                body: start..statements.len(),
            });
        }
        Ok(Self { statements, blocks })
    }

    /// Call `f` with the opcode and arguments of every command call in the
    /// script,
    /// including calls inside expressions and inside other calls'
    /// arguments.
    pub fn for_each_call(&self, f: &mut dyn FnMut(u16, &[Arg])) {
        fn value(v: &Value, f: &mut dyn FnMut(u16, &[Arg])) {
            if let Value::Call(c) = v {
                f(c.opcode, &c.args);
                args(&c.args, f);
            }
        }
        fn args(list: &[Arg], f: &mut dyn FnMut(u16, &[Arg])) {
            for a in list {
                match a {
                    Arg::Value(v) => value(v, f),
                    Arg::FormatVars(vs) => vs.iter().for_each(|v| value(v, f)),
                    _ => {}
                }
            }
        }
        fn expr(e: &Expr, f: &mut dyn FnMut(u16, &[Arg])) {
            for t in &e.tokens {
                if let Token::Value(v) = t {
                    value(v, f);
                }
            }
        }
        for s in &self.statements {
            match s {
                Stmt::Call {
                    opcode, args: a, ..
                } => {
                    f(*opcode, a);
                    args(a, f);
                }
                Stmt::Set { expr: e, .. }
                | Stmt::If { expr: e, .. }
                | Stmt::ElseIf { expr: e, .. }
                | Stmt::While { expr: e, .. } => expr(e, f),
                _ => {}
            }
        }
    }

    /// Whether the script has any block of this type.
    pub fn has_block(&self, kind: u16) -> bool {
        self.blocks.iter().any(|b| b.kind == kind)
    }

    /// Run every block of type `kind` that `accept` lets through (given
    /// the block's arguments), in script order. A `return` or an error in
    /// one block ends the whole run, as in the original, and is returned.
    pub fn run_blocks<H: Host>(
        &self,
        kind: u16,
        machine: &mut Machine<'_, H>,
        accept: &mut dyn FnMut(&[Arg]) -> bool,
    ) -> Outcome {
        for block in self.blocks.iter().filter(|b| b.kind == kind) {
            if !accept(&block.args) {
                continue;
            }
            match machine.run(&self.statements[block.body.clone()]) {
                Outcome::Finished => {}
                Outcome::Halted { line, error } => {
                    return Outcome::Halted {
                        line: block.body.start + line,
                        error,
                    }
                }
                stopped => return stopped,
            }
        }
        Outcome::Finished
    }

    /// Run the blocks picked in `selected` (one entry per block of
    /// [`Program::blocks`]), in script order, as one run of the script:
    /// a `return` or an error in one block ends the whole run.
    pub fn run_selected<H: Host>(
        &self,
        selected: &[bool],
        machine: &mut Machine<'_, H>,
    ) -> Outcome {
        for (block, _) in self.blocks.iter().zip(selected).filter(|(_, on)| **on) {
            match machine.run(&self.statements[block.body.clone()]) {
                Outcome::Finished => {}
                Outcome::Halted { line, error } => {
                    return Outcome::Halted {
                        line: block.body.start + line,
                        error,
                    }
                }
                stopped => return stopped,
            }
        }
        Outcome::Finished
    }

    /// Run a script without blocks (a quest stage or dialogue result)
    /// from its first statement.
    pub fn run_result<H: Host>(&self, machine: &mut Machine<'_, H>) -> Outcome {
        machine.run(&self.statements)
    }
}

/// The number of the block type called `name` (case-insensitive), e.g.
/// `"GameMode"`.
pub fn block_type(tables: &ExeTables, name: &str) -> Option<u16> {
    tables
        .blocks
        .iter()
        .position(|b| b.name.eq_ignore_ascii_case(name))
        .map(|i| i as u16)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exe::RawCommand;
    use fnv_esm::script::ScriptHeader;

    fn tables() -> ExeTables {
        let cmd = |op: u16, name: &str| RawCommand {
            opcode: op,
            name: name.into(),
            short_name: String::new(),
            needs_ref: false,
            params: vec![],
            has_condition_eval: false,
            parse_fn: 0,
            flags: 0,
        };
        ExeTables {
            blocks: vec![cmd(0, "GameMode"), cmd(1, "MenuMode"), cmd(2, "OnActivate")],
            script: (0..0x280u16).map(|i| cmd(0x1000 + i, "Command")).collect(),
            ..Default::default()
        }
    }

    fn stmt(op: u16, data: &[u8]) -> Vec<u8> {
        let mut v = op.to_le_bytes().to_vec();
        v.extend_from_slice(&(data.len() as u16).to_le_bytes());
        v.extend_from_slice(data);
        v
    }

    fn script(bytecode: Vec<u8>) -> EmbeddedScript {
        EmbeddedScript {
            header: ScriptHeader::parse(&[0; 20]).unwrap(),
            bytecode,
            source: None,
            locals: Vec::new(),
            refs: Vec::new(),
        }
    }

    #[test]
    fn finds_blocks_even_with_a_missing_end() {
        let begin = |kind: u16| {
            let mut d = kind.to_le_bytes().to_vec();
            d.extend_from_slice(&[0; 4]);
            stmt(0x10, &d)
        };
        let mut code = stmt(0x1D, &[]);
        code.extend(begin(0));
        code.extend(stmt(0x1005, &[0, 0]));
        code.extend(stmt(0x11, &[]));
        code.extend(begin(2));
        code.extend(stmt(0x1005, &[0, 0]));
        // No `end` before the next block.
        code.extend(begin(1));
        code.extend(stmt(0x1E, &[]));
        let p = Program::compile(&tables(), &script(code)).unwrap();
        assert_eq!(p.statements.len(), 8);
        let found: Vec<_> = p.blocks.iter().map(|b| (b.kind, b.body.clone())).collect();
        assert_eq!(found, vec![(0, 2..4), (2, 5..6), (1, 7..8)]);
        assert_eq!(block_type(&tables(), "onactivate"), Some(2));
        assert_eq!(block_type(&tables(), "OnHit"), None);
        // A result script: no blocks at all.
        let p = Program::compile(&tables(), &script(stmt(0x1005, &[0, 0]))).unwrap();
        assert!(p.blocks.is_empty() && p.statements.len() == 1);
        // Bytecode that does not split into statements is an error.
        assert!(Program::compile(&tables(), &script(vec![0x10, 0, 9, 0, 1])).is_err());
    }

    #[test]
    fn visits_every_call() {
        // A statement call, then `if Command6 ... ` with the call nested
        // in the condition.
        let mut code = stmt(0x1005, &[0, 0]);
        let expr = b" X\x06\x10\x00\x00";
        let mut cond = vec![1, 0, expr.len() as u8, 0];
        cond.extend_from_slice(expr);
        code.extend(stmt(0x16, &cond));
        code.extend(stmt(0x1007, &[0, 0]));
        code.extend(stmt(0x19, &[]));
        let p = Program::compile(&tables(), &script(code)).unwrap();
        let mut seen = Vec::new();
        p.for_each_call(&mut |op, _| seen.push(op));
        assert_eq!(seen, [0x1005, 0x1006, 0x1007]);
    }

    /// Mutated bytecode compiles or errors, and whatever compiles runs to
    /// an outcome: no panics, no endless loops.
    #[test]
    fn fuzz_compile_and_run() {
        use crate::vm::{CallSite, Host, Locals, Machine};
        use fnv_esm::FormId;
        struct Empty(Locals);
        impl Host for Empty {
            fn local(&mut self, index: u32) -> Option<f64> {
                self.0.get(index)
            }
            fn set_local(&mut self, index: u32, value: f64) -> bool {
                self.0.set(index, value)
            }
            fn global(&mut self, _: FormId) -> Option<f64> {
                Some(1.0)
            }
            fn set_global(&mut self, _: FormId, _: f32) -> bool {
                true
            }
            fn variable(&mut self, _: FormId, _: u16) -> Option<f64> {
                Some(1.0)
            }
            fn set_variable(&mut self, _: FormId, _: u16, _: f64) -> bool {
                true
            }
            fn form_value(&mut self, f: FormId) -> f64 {
                f.0 as f64
            }
            fn call(&mut self, _: &CallSite<'_>) -> Option<f64> {
                Some(1.0)
            }
        }
        let expr = |tokens: &[u8]| {
            let mut v = (tokens.len() as u16).to_le_bytes().to_vec();
            v.extend_from_slice(tokens);
            v
        };
        let mut code = stmt(0x10, &[0, 0, 0, 0, 0, 0]);
        let mut cond = vec![1, 0];
        cond.extend(expr(b" s\x01\x00 3 == 7 2 / 1.5 * 0 % ||"));
        code.extend(stmt(0x16, &cond));
        let mut set = b"s\x01\x00".to_vec();
        set.extend(expr(b" s\x01\x00 1 + ~"));
        code.extend(stmt(0x15, &set));
        code.extend(stmt(0x17, &[1, 0]));
        code.extend(stmt(0x1005, &[0, 0]));
        code.extend(stmt(0x19, &[]));
        code.extend(stmt(0x1E, &[]));
        code.extend(stmt(0x11, &[]));
        let t = tables();
        fnv_testkit::fuzz(0x5C21, 20_000, &[code], |bytes| {
            let mut sc = script(bytes);
            sc.locals.push(fnv_esm::script::LocalVar {
                index: 1,
                is_integer: true,
                name: "x".into(),
            });
            let Ok(p) = Program::compile(&t, &sc) else {
                return;
            };
            let mut host = Empty(Locals::for_script(&sc));
            let mut m = Machine {
                script: &sc,
                host: &mut host,
                this: None,
            };
            for kind in 0..3 {
                let _ = p.run_blocks(kind, &mut m, &mut |_| true);
            }
            let _ = p.run_result(&mut m);
        });
    }
}
