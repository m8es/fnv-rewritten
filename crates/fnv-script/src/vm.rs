//! The script virtual machine: expression evaluation and the statement
//! runner. Commands themselves are supplied by a [`Host`].
//!
//! Behaviour follows the original runner, quirks included:
//!
//! * **Typed operands.** A literal written with digits only is a 32-bit
//!   integer; every other operand (other literals, variables, globals,
//!   command results) is a double. Arithmetic on two integers stays integer
//!   (`7 / 2` is 3, overflow wraps); mixed arithmetic is done in doubles.
//!   Comparisons and `&&`/`||` give integer 0 or 1. `%` truncates both
//!   sides to integers first.
//! * **No short-circuit.** Expressions are postfix, so both sides of `&&`
//!   and `||` (including command calls) are always evaluated.
//! * **Errors stop the script.** Dividing (or `%`) by zero, an operator
//!   without operands, or values left over at the end stop this run of the
//!   script, as do a failing command and a `set` whose target is missing.
//! * **`if` by line counts.** Each `if`/`elseif`/`else` carries the number
//!   of statements to skip when its branch is not taken. The runner keeps
//!   up to ten nested "a branch of this `if` has run" flags; skipped
//!   statements are not looked at, so their nested `if`s never touch the
//!   flags. (The original has no bound check past ten levels; here deeper
//!   nesting is an error.)
//! * **`set` converts.** Assigning to a `short`/`long` truncates towards
//!   zero; a global is stored as a 32-bit float.

use crate::args::{Arg, Value};
use crate::expr::{Expr, Op, Stmt, Token};
use fnv_esm::script::{EmbeddedScript, ScriptRef};
use fnv_esm::FormId;
use std::fmt;

/// Deepest `if` nesting the runner tracks.
pub const MAX_IF_DEPTH: usize = 10;
/// Operand stack size of the original evaluator.
pub const MAX_OPERANDS: usize = 32;

/// Why a script run stopped early.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum RunError {
    DivideByZero,
    /// An operator had too few operands.
    StackUnderflow,
    /// More than [`MAX_OPERANDS`] operands were pending.
    StackOverflow,
    /// The expression left no value, or more than one.
    Syntax,
    /// A reference-list index or variable the script uses does not exist.
    MissingReference(u16),
    /// The host could not supply a global or another script's variable.
    MissingVariable,
    /// The host reported that a command failed.
    CommandFailed(u16),
    /// `if` nested deeper than [`MAX_IF_DEPTH`].
    IfTooDeep,
    /// A statement this VM does not run yet (the extender's `while`).
    Unsupported(&'static str),
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::DivideByZero => write!(f, "division by zero"),
            RunError::StackUnderflow => write!(f, "operator without operands"),
            RunError::StackOverflow => write!(f, "expression too deep"),
            RunError::Syntax => write!(f, "expression does not reduce to one value"),
            RunError::MissingReference(i) => write!(f, "reference {i} is not in the script"),
            RunError::MissingVariable => write!(f, "variable or global not found"),
            RunError::CommandFailed(op) => write!(f, "command 0x{op:04X} failed"),
            RunError::IfTooDeep => write!(f, "if nested deeper than {MAX_IF_DEPTH}"),
            RunError::Unsupported(what) => write!(f, "{what} is not supported yet"),
        }
    }
}

impl std::error::Error for RunError {}

/// One command call for the host to carry out.
pub struct CallSite<'a> {
    pub opcode: u16,
    /// The reference the command is called on (`Ref.Command`), if any.
    pub on: Option<ScriptRef>,
    pub args: &'a [Arg],
    /// The calling script, for its reference list.
    pub script: &'a EmbeddedScript,
}

/// The world the VM runs in, including the running script's own
/// variables: the host owns every script instance's [`Locals`], so a
/// command that runs another script (a quest stage's result, say) can
/// reach any instance, the caller's included. Forms are plugin-local IDs
/// from the script's reference list.
pub trait Host {
    /// Variable `index` of the running script instance.
    fn local(&mut self, index: u32) -> Option<f64>;
    /// Assign it (truncating for `short`/`long`); false if it does not exist.
    fn set_local(&mut self, index: u32, value: f64) -> bool;
    /// Value of a global variable.
    fn global(&mut self, global: FormId) -> Option<f64>;
    /// Assign a global; false if it does not exist.
    fn set_global(&mut self, global: FormId, value: f32) -> bool;
    /// Variable `index` of the script attached to `owner` (a quest or a
    /// reference).
    fn variable(&mut self, owner: FormId, index: u16) -> Option<f64>;
    /// Assign such a variable; false if the owner has no script variables.
    fn set_variable(&mut self, owner: FormId, index: u16, value: f64) -> bool;
    /// The number a form stands for when used as a value (its form ID in
    /// the running game).
    fn form_value(&mut self, form: FormId) -> f64;
    /// Run a command; `None` if it failed, which stops the script.
    fn call(&mut self, call: &CallSite<'_>) -> Option<f64>;
}

/// A script instance's local variables.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Locals {
    /// (variable index, value, is `short`/`long`).
    values: Vec<(u32, f64, bool)>,
}

impl Locals {
    /// All of a script's variables, zeroed.
    pub fn for_script(script: &EmbeddedScript) -> Self {
        Self {
            values: script
                .locals
                .iter()
                .map(|l| (l.index, 0.0, l.is_integer))
                .collect(),
        }
    }

    pub fn get(&self, index: u32) -> Option<f64> {
        self.values
            .iter()
            .find(|v| v.0 == index)
            .map(|&(_, value, _)| value)
    }

    /// Assign, truncating towards zero for `short`/`long` variables.
    /// False if the variable does not exist.
    pub fn set(&mut self, index: u32, value: f64) -> bool {
        match self.values.iter_mut().find(|v| v.0 == index) {
            Some(slot) => {
                slot.1 = if slot.2 { (value as i32) as f64 } else { value };
                true
            }
            None => false,
        }
    }
}

/// An operand: the evaluator's integer or double.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Operand {
    Int(i32),
    Float(f64),
}

impl Operand {
    fn as_f64(self) -> f64 {
        match self {
            Operand::Int(i) => i as f64,
            Operand::Float(f) => f,
        }
    }

    fn truthy(self) -> bool {
        match self {
            Operand::Int(i) => i != 0,
            Operand::Float(f) => f != 0.0,
        }
    }

    /// Truncated to an integer, as `%` does with doubles.
    fn truncated(self) -> i32 {
        match self {
            Operand::Int(i) => i,
            Operand::Float(f) => f as i32,
        }
    }
}

fn binary(op: Op, a: Operand, b: Operand) -> Result<Operand, RunError> {
    use Operand::{Float, Int};
    let flag = |v: bool| Ok(Int(v as i32));
    let arithmetic = |int: fn(i32, i32) -> i32, float: fn(f64, f64) -> f64| {
        Ok(match (a, b) {
            (Int(x), Int(y)) => Int(int(x, y)),
            _ => Float(float(a.as_f64(), b.as_f64())),
        })
    };
    // Comparisons between two integers are exact; otherwise in doubles.
    let compare = |int: fn(&i32, &i32) -> bool, float: fn(&f64, &f64) -> bool| match (a, b) {
        (Int(x), Int(y)) => flag(int(&x, &y)),
        _ => flag(float(&a.as_f64(), &b.as_f64())),
    };
    match op {
        Op::And => flag(a.truthy() && b.truthy()),
        Op::Or => flag(a.truthy() || b.truthy()),
        Op::Eq => compare(i32::eq, f64::eq),
        Op::Ne => compare(i32::ne, f64::ne),
        Op::Lt => compare(i32::lt, f64::lt),
        Op::Le => compare(i32::le, f64::le),
        Op::Gt => compare(i32::gt, f64::gt),
        Op::Ge => compare(i32::ge, f64::ge),
        Op::Add => arithmetic(i32::wrapping_add, |x, y| x + y),
        Op::Sub => arithmetic(i32::wrapping_sub, |x, y| x - y),
        Op::Mul => arithmetic(i32::wrapping_mul, |x, y| x * y),
        Op::Div => {
            if !b.truthy() {
                return Err(RunError::DivideByZero);
            }
            arithmetic(i32::wrapping_div, |x, y| x / y)
        }
        Op::Mod => {
            if !b.truthy() {
                return Err(RunError::DivideByZero);
            }
            // A double divisor between -1 and 1 truncates to zero; the
            // original then divides by zero. Treated as that error.
            match b.truncated() {
                0 => Err(RunError::DivideByZero),
                d => Ok(Int(a.truncated().wrapping_rem(d))),
            }
        }
        Op::Neg => Err(RunError::Syntax),
    }
}

/// A script being run: its code and the world.
pub struct Machine<'a, H: Host> {
    pub script: &'a EmbeddedScript,
    pub host: &'a mut H,
    /// The reference the script runs on, used by commands called without
    /// an explicit `Ref.` prefix.
    pub this: Option<ScriptRef>,
}

/// How a run of statements ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Ran to the end of the statements (or to `end`).
    Finished,
    /// A `return` statement stopped the script for this run.
    Returned,
    /// An error stopped the script; `line` is the statement's index.
    Halted { line: usize, error: RunError },
}

impl<H: Host> Machine<'_, H> {
    fn reference(&self, index: u16) -> Result<ScriptRef, RunError> {
        self.script
            .refs
            .get((index as usize).wrapping_sub(1))
            .copied()
            .ok_or(RunError::MissingReference(index))
    }

    /// The form a reference-list entry names: directly, or through a `ref`
    /// variable holding a form ID.
    fn form(&mut self, index: u16) -> Result<FormId, RunError> {
        match self.reference(index)? {
            ScriptRef::Form(f) => Ok(f),
            ScriptRef::Local(l) => {
                let value = self.host.local(l).ok_or(RunError::MissingVariable)?;
                Ok(FormId(value as u32))
            }
        }
    }

    fn value(&mut self, v: &Value) -> Result<f64, RunError> {
        Ok(match v {
            Value::Int(i) => *i as f64,
            Value::Float(f) => *f,
            Value::Local { index, .. } => self
                .host
                .local(*index as u32)
                .ok_or(RunError::MissingVariable)?,
            Value::Global(i) => {
                let global = self.form(*i)?;
                self.host.global(global).ok_or(RunError::MissingVariable)?
            }
            Value::RefLocal {
                reference, index, ..
            } => {
                let owner = self.form(*reference)?;
                self.host
                    .variable(owner, *index)
                    .ok_or(RunError::MissingVariable)?
            }
            Value::FormValue(i) => match self.reference(*i)? {
                ScriptRef::Form(f) => self.host.form_value(f),
                ScriptRef::Local(l) => self.host.local(l).ok_or(RunError::MissingVariable)?,
            },
            Value::Call(c) => self.call(c.on, c.opcode, &c.args)?,
        })
    }

    fn call(&mut self, on: Option<u16>, opcode: u16, args: &[Arg]) -> Result<f64, RunError> {
        let on = match on {
            Some(i) => Some(self.reference(i)?),
            None => self.this,
        };
        let site = CallSite {
            opcode,
            on,
            args,
            script: self.script,
        };
        self.host.call(&site).ok_or(RunError::CommandFailed(opcode))
    }

    /// Evaluate a postfix expression to the double the game would get.
    pub fn eval(&mut self, expr: &Expr) -> Result<f64, RunError> {
        let mut stack = [Operand::Int(0); MAX_OPERANDS];
        let mut depth = 0usize;
        for token in &expr.tokens {
            let operand = match token {
                Token::Integer(i) => Operand::Int(*i),
                Token::Number(n) => Operand::Float(*n),
                Token::Value(v) => Operand::Float(self.value(v)?),
                Token::Op(Op::Neg) => {
                    depth = depth.checked_sub(1).ok_or(RunError::StackUnderflow)?;
                    match stack[depth] {
                        Operand::Int(i) => Operand::Int(i.wrapping_neg()),
                        Operand::Float(f) => Operand::Float(-f),
                    }
                }
                Token::Op(op) => {
                    depth = depth.checked_sub(2).ok_or(RunError::StackUnderflow)?;
                    binary(*op, stack[depth], stack[depth + 1])?
                }
            };
            *stack.get_mut(depth).ok_or(RunError::StackOverflow)? = operand;
            depth += 1;
        }
        match depth {
            1 => Ok(stack[0].as_f64()),
            _ => Err(RunError::Syntax),
        }
    }

    fn set(&mut self, target: &Value, value: f64) -> Result<(), RunError> {
        let done = match target {
            Value::Local { index, .. } => self.host.set_local(*index as u32, value),
            Value::Global(i) => {
                let global = self.form(*i)?;
                self.host.set_global(global, value as f32)
            }
            Value::RefLocal {
                reference, index, ..
            } => {
                let owner = self.form(*reference)?;
                self.host.set_variable(owner, *index, value)
            }
            _ => false,
        };
        done.then_some(()).ok_or(RunError::MissingVariable)
    }

    /// Run statements from the start until `end`, `return`, an error or
    /// the last statement. Pass one block's statements (after its `begin`)
    /// or a whole result script.
    pub fn run(&mut self, statements: &[Stmt]) -> Outcome {
        // Per nesting level: 0 unused, else ACTIVE with PASSED once a
        // branch of that `if` has run.
        const ACTIVE: u8 = 1;
        const PASSED: u8 = 2;
        let mut flags = [0u8; MAX_IF_DEPTH];
        let mut depth = 0usize;
        let mut skip = 0usize;
        for (line, stmt) in statements.iter().enumerate() {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let halted = |error| Outcome::Halted { line, error };
            match stmt {
                Stmt::End => return Outcome::Finished,
                Stmt::Return => return Outcome::Returned,
                Stmt::Begin { .. } | Stmt::ScriptName | Stmt::Declare(_) => {}
                Stmt::Set { target, expr } => {
                    if let Err(e) = self.eval(expr).and_then(|v| self.set(target, v)) {
                        return halted(e);
                    }
                }
                Stmt::If { jump, expr } | Stmt::ElseIf { jump, expr } => {
                    if matches!(stmt, Stmt::If { .. }) {
                        if flags[depth] != 0 {
                            depth += 1;
                        }
                        if depth == MAX_IF_DEPTH {
                            return halted(RunError::IfTooDeep);
                        }
                        flags[depth] = ACTIVE;
                    }
                    // Once a branch has run, later conditions are not
                    // evaluated at all.
                    let take = if flags[depth] & PASSED != 0 {
                        false
                    } else {
                        match self.eval(expr) {
                            Ok(v) => v != 0.0,
                            Err(e) => return halted(e),
                        }
                    };
                    if take {
                        flags[depth] |= PASSED;
                    } else {
                        skip += *jump as usize;
                    }
                }
                Stmt::Else { jump } => {
                    if flags[depth] & PASSED == 0 {
                        flags[depth] |= PASSED;
                    } else {
                        skip += *jump as usize;
                    }
                }
                Stmt::EndIf => {
                    flags[depth] = 0;
                    depth = depth.saturating_sub(1);
                }
                Stmt::Call { on, opcode, args } => {
                    if let Err(e) = self.call(*on, *opcode, args) {
                        return halted(e);
                    }
                }
                Stmt::While { .. } | Stmt::EndWhile => {
                    return halted(RunError::Unsupported("while"));
                }
            }
        }
        Outcome::Finished
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::Call;
    use fnv_esm::script::{LocalVar, ScriptHeader};

    /// A host with one global (form 0x10), one quest (form 0x20) with
    /// variables, and commands that record their calls: 0x1001 returns its
    /// first argument, 0x1002 fails, anything else returns 0.
    #[derive(Default)]
    struct World {
        locals: Locals,
        global: f32,
        quest_vars: Vec<(u16, f64)>,
        calls: Vec<(u16, Option<ScriptRef>)>,
    }

    impl Host for World {
        fn local(&mut self, index: u32) -> Option<f64> {
            self.locals.get(index)
        }
        fn set_local(&mut self, index: u32, value: f64) -> bool {
            self.locals.set(index, value)
        }
        fn global(&mut self, g: FormId) -> Option<f64> {
            (g.0 == 0x10).then_some(self.global as f64)
        }
        fn set_global(&mut self, g: FormId, value: f32) -> bool {
            self.global = value;
            g.0 == 0x10
        }
        fn variable(&mut self, owner: FormId, index: u16) -> Option<f64> {
            (owner.0 == 0x20)
                .then(|| self.quest_vars.iter().find(|v| v.0 == index).map(|v| v.1))
                .flatten()
        }
        fn set_variable(&mut self, owner: FormId, index: u16, value: f64) -> bool {
            self.quest_vars.retain(|v| v.0 != index);
            self.quest_vars.push((index, value));
            owner.0 == 0x20
        }
        fn form_value(&mut self, form: FormId) -> f64 {
            form.0 as f64
        }
        fn call(&mut self, call: &CallSite<'_>) -> Option<f64> {
            self.calls.push((call.opcode, call.on));
            match call.opcode {
                0x1001 => match call.args.first() {
                    Some(Arg::Value(Value::Int(i))) => Some(*i as f64),
                    _ => Some(0.0),
                },
                0x1002 => None,
                _ => Some(0.0),
            }
        }
    }

    fn script() -> EmbeddedScript {
        EmbeddedScript {
            header: ScriptHeader::parse(&[0; 20]).unwrap(),
            bytecode: Vec::new(),
            source: None,
            locals: vec![
                LocalVar {
                    index: 1,
                    is_integer: true,
                    name: "count".into(),
                },
                LocalVar {
                    index: 2,
                    is_integer: false,
                    name: "timer".into(),
                },
            ],
            // 1: the global, 2: the quest, 3: a ref variable (local 2).
            refs: vec![
                ScriptRef::Form(FormId(0x10)),
                ScriptRef::Form(FormId(0x20)),
                ScriptRef::Local(2),
            ],
        }
    }

    fn int(i: i32) -> Token {
        Token::Integer(i)
    }
    fn num(n: f64) -> Token {
        Token::Number(n)
    }
    fn local(index: u16) -> Value {
        Value::Local { kind: b's', index }
    }
    fn expr(tokens: Vec<Token>) -> Expr {
        Expr {
            tokens,
            stack_error: false,
        }
    }
    fn call(opcode: u16, arg: i32) -> Token {
        Token::Value(Value::Call(Box::new(Call {
            opcode,
            on: None,
            args: vec![Arg::Value(Value::Int(arg))],
        })))
    }

    fn eval(tokens: Vec<Token>) -> Result<f64, RunError> {
        let s = script();
        let mut world = World {
            locals: Locals::for_script(&s),
            ..Default::default()
        };
        Machine {
            script: &s,
            host: &mut world,
            this: None,
        }
        .eval(&expr(tokens))
    }

    #[test]
    fn integer_literals_divide_as_integers() {
        use Op::*;
        assert_eq!(eval(vec![int(7), int(2), Token::Op(Div)]), Ok(3.0));
        assert_eq!(eval(vec![int(7), num(2.0), Token::Op(Div)]), Ok(3.5));
        assert_eq!(eval(vec![num(7.5), int(2), Token::Op(Mod)]), Ok(1.0));
        assert_eq!(
            eval(vec![int(7), Token::Op(Neg), int(2), Token::Op(Div)]),
            Ok(-3.0)
        );
        // A command result is a double even when whole.
        assert_eq!(eval(vec![call(0x1001, 7), int(2), Token::Op(Div)]), Ok(3.5));
        assert_eq!(
            eval(vec![int(i32::MAX), int(1), Token::Op(Add)]),
            Ok(i32::MIN as f64),
            "integer overflow wraps"
        );
        assert_eq!(
            eval(vec![
                int(1),
                int(2),
                Token::Op(Lt),
                num(0.5),
                Token::Op(And)
            ]),
            Ok(1.0)
        );
        assert_eq!(eval(vec![int(3), num(3.0), Token::Op(Eq)]), Ok(1.0));
    }

    #[test]
    fn expression_errors() {
        use Op::*;
        assert_eq!(
            eval(vec![int(1), int(0), Token::Op(Div)]),
            Err(RunError::DivideByZero)
        );
        assert_eq!(
            eval(vec![num(1.0), num(0.0), Token::Op(Div)]),
            Err(RunError::DivideByZero)
        );
        assert_eq!(
            eval(vec![int(1), num(0.5), Token::Op(Mod)]),
            Err(RunError::DivideByZero)
        );
        assert_eq!(
            eval(vec![int(1), Token::Op(Add)]),
            Err(RunError::StackUnderflow)
        );
        assert_eq!(eval(vec![Token::Op(Neg)]), Err(RunError::StackUnderflow));
        assert_eq!(eval(vec![int(1), int(2)]), Err(RunError::Syntax));
        assert_eq!(eval(vec![]), Err(RunError::Syntax));
        assert_eq!(eval(vec![int(1); 33]), Err(RunError::StackOverflow));
        assert_eq!(
            eval(vec![call(0x1002, 0)]),
            Err(RunError::CommandFailed(0x1002))
        );
        assert_eq!(
            eval(vec![Token::Value(Value::Global(9))]),
            Err(RunError::MissingReference(9))
        );
    }

    #[test]
    fn both_sides_of_a_logical_operator_run() {
        let s = script();
        let mut world = World {
            locals: Locals::for_script(&s),
            ..Default::default()
        };
        let mut m = Machine {
            script: &s,
            host: &mut world,
            this: None,
        };
        let e = expr(vec![call(0x1001, 0), call(0x1003, 0), Token::Op(Op::And)]);
        assert_eq!(m.eval(&e), Ok(0.0));
        assert_eq!(world.calls.len(), 2, "no short-circuit");
    }

    fn run(statements: &[Stmt]) -> (Outcome, Locals, World) {
        let s = script();
        let mut world = World {
            locals: Locals::for_script(&s),
            ..Default::default()
        };
        let outcome = Machine {
            script: &s,
            host: &mut world,
            this: Some(ScriptRef::Form(FormId(0x99))),
        }
        .run(statements);
        (outcome, world.locals.clone(), world)
    }

    fn set(index: u16, tokens: Vec<Token>) -> Stmt {
        Stmt::Set {
            target: local(index),
            expr: expr(tokens),
        }
    }
    fn if_(jump: u16, tokens: Vec<Token>) -> Stmt {
        Stmt::If {
            jump,
            expr: expr(tokens),
        }
    }
    fn elseif(jump: u16, tokens: Vec<Token>) -> Stmt {
        Stmt::ElseIf {
            jump,
            expr: expr(tokens),
        }
    }

    #[test]
    fn set_converts_by_target_type() {
        let (outcome, locals, world) = run(&[
            set(1, vec![num(2.9)]),
            set(2, vec![num(2.9)]),
            Stmt::Set {
                target: Value::Global(1),
                expr: expr(vec![Token::Value(local(1)), num(0.25), Token::Op(Op::Add)]),
            },
            Stmt::Set {
                target: Value::RefLocal {
                    reference: 2,
                    kind: b'f',
                    index: 4,
                },
                expr: expr(vec![
                    Token::Value(Value::Global(1)),
                    int(2),
                    Token::Op(Op::Mul),
                ]),
            },
        ]);
        assert_eq!(outcome, Outcome::Finished);
        assert_eq!((locals.get(1), locals.get(2)), (Some(2.0), Some(2.9)));
        assert_eq!(world.global, 2.25);
        assert_eq!(world.quest_vars, vec![(4, 4.5)]);
        // Negative values truncate towards zero.
        let (_, locals, _) = run(&[set(1, vec![num(2.9), Token::Op(Op::Neg)])]);
        assert_eq!(locals.get(1), Some(-2.0));
    }

    #[test]
    fn if_chains_take_exactly_one_branch() {
        // if c == K: count = 10 / elseif 1: count = 20 / else: count = 30;
        // then timer = 1 in every case.
        let chain = |k: i32| {
            vec![
                if_(1, vec![int(k), int(1), Token::Op(Op::Eq)]),
                set(1, vec![int(10)]),
                elseif(1, vec![int(k), int(2), Token::Op(Op::Eq)]),
                set(1, vec![int(20)]),
                Stmt::Else { jump: 1 },
                set(1, vec![int(30)]),
                Stmt::EndIf,
                set(2, vec![int(1)]),
            ]
        };
        for (k, want) in [(1, 10.0), (2, 20.0), (3, 30.0)] {
            let (outcome, locals, _) = run(&chain(k));
            assert_eq!(outcome, Outcome::Finished);
            assert_eq!(
                (locals.get(1), locals.get(2)),
                (Some(want), Some(1.0)),
                "k = {k}"
            );
        }
    }

    #[test]
    fn later_conditions_are_not_evaluated_after_a_taken_branch() {
        let (outcome, _, world) = run(&[
            if_(1, vec![int(1)]),
            set(1, vec![int(1)]),
            // Would fail if evaluated.
            elseif(1, vec![call(0x1002, 0)]),
            set(1, vec![int(2)]),
            Stmt::EndIf,
        ]);
        assert_eq!(outcome, Outcome::Finished);
        assert!(world.calls.is_empty());
    }

    #[test]
    fn nested_ifs_in_skipped_branches_are_not_looked_at() {
        let (outcome, locals, _) = run(&[
            if_(4, vec![int(0)]),
            // Skipped as a block of four statements, nested if included.
            if_(1, vec![int(1)]),
            set(1, vec![int(5)]),
            Stmt::EndIf,
            set(1, vec![int(6)]),
            Stmt::Else { jump: 1 },
            set(2, vec![int(7)]),
            Stmt::EndIf,
            // A second, separate if still works afterwards.
            if_(1, vec![int(1)]),
            set(1, vec![int(8)]),
            Stmt::EndIf,
        ]);
        assert_eq!(outcome, Outcome::Finished);
        assert_eq!((locals.get(1), locals.get(2)), (Some(8.0), Some(7.0)));
    }

    #[test]
    fn nested_ifs_keep_separate_state() {
        let (_, locals, _) = run(&[
            if_(5, vec![int(1)]),
            if_(1, vec![int(0)]),
            set(1, vec![int(1)]),
            Stmt::Else { jump: 1 },
            set(1, vec![int(2)]),
            Stmt::EndIf,
            // Outer else: outer branch already ran, so this is skipped.
            Stmt::Else { jump: 1 },
            set(2, vec![int(9)]),
            Stmt::EndIf,
        ]);
        assert_eq!((locals.get(1), locals.get(2)), (Some(2.0), Some(0.0)));
    }

    #[test]
    fn return_end_errors_and_calls() {
        let call_on = |on| Stmt::Call {
            on,
            opcode: 0x1005,
            args: vec![],
        };
        let (outcome, locals, world) = run(&[
            call_on(None),
            call_on(Some(2)),
            Stmt::Return,
            set(1, vec![int(1)]),
        ]);
        assert_eq!(outcome, Outcome::Returned);
        assert_eq!(locals.get(1), Some(0.0));
        assert_eq!(
            world.calls,
            vec![
                (0x1005, Some(ScriptRef::Form(FormId(0x99)))),
                (0x1005, Some(ScriptRef::Form(FormId(0x20))))
            ],
            "without a prefix the command runs on the script's own reference"
        );
        let (outcome, locals, _) = run(&[Stmt::End, set(1, vec![int(1)])]);
        assert_eq!((outcome, locals.get(1)), (Outcome::Finished, Some(0.0)));
        let (outcome, locals, _) = run(&[
            set(1, vec![int(1)]),
            set(1, vec![int(1), int(0), Token::Op(Op::Div)]),
            set(1, vec![int(3)]),
        ]);
        assert_eq!(
            outcome,
            Outcome::Halted {
                line: 1,
                error: RunError::DivideByZero
            }
        );
        assert_eq!(locals.get(1), Some(1.0), "nothing after the error runs");
        // Eleven nested ifs are one too many.
        let deep: Vec<Stmt> = (0..11).map(|_| if_(0, vec![int(1)])).collect();
        assert!(matches!(
            run(&deep).0,
            Outcome::Halted {
                line: 10,
                error: RunError::IfTooDeep
            }
        ));
    }
}
