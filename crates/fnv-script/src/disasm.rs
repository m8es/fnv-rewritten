//! Source-like listing of compiled scripts.
//!
//! Turns bytecode back into text shaped like the script source: one line
//! per statement, block keywords, `set … to …`, infix conditions, and
//! commands with their arguments, indented by nesting. Names come from:
//!
//! * commands and block types: the executable's tables;
//! * local variables: the script's own `SCVR` names;
//! * forms and globals: the script's reference list (`SCRO`), turned into
//!   EditorIDs by the caller's `form_name`.
//!
//! * other scripts' variables (`Quest.variable`): the caller's
//!   `variable_name`, which knows the script attached to a form.
//!
//! What the bytecode does not keep cannot be printed: comments, the script
//! name, and the words for enumerated arguments (printed as numbers).
//!
//! [`source_lines`] gives the matching view of a source text, so listings
//! can be checked against `SCTX` line by line.

use crate::args::{Arg, Call, Value};
use crate::exe::ExeTables;
use crate::expr::{decode_stmt, to_infix, ExprError, Stmt};
use fnv_esm::script::{EmbeddedScript, ScriptRef, StatementOp};
use fnv_esm::FormId;

/// One statement of a listing.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// Nesting depth, for indentation.
    pub depth: usize,
    /// The statement's first word, lowercase: a keyword or a command name
    /// (without any `Ref.` prefix).
    pub head: String,
    pub text: String,
}

/// Where names that are not in the script itself come from. Forms are the
/// plugin-local IDs of the script's reference list.
pub struct Names<'a> {
    /// EditorID of a form; forms without one print as their ID.
    pub form: &'a dyn Fn(FormId) -> Option<String>,
    /// Name of variable `index` of the script attached to a form (a quest
    /// or a reference); unknown ones print as `var<index>`.
    pub variable: &'a dyn Fn(FormId, u32) -> Option<String>,
}

impl Names<'_> {
    /// No outside names: forms print as IDs, foreign variables by index.
    pub const NONE: Names<'static> = Names {
        form: &|_| None,
        variable: &|_, _| None,
    };
}

struct Printer<'a> {
    tables: &'a ExeTables,
    script: &'a EmbeddedScript,
    names: &'a Names<'a>,
}

impl Printer<'_> {
    fn local(&self, index: u32) -> String {
        self.script
            .locals
            .iter()
            .find(|l| l.index == index)
            .map_or_else(|| format!("local{index}"), |l| l.name.clone())
    }

    /// Text for entry `index` (1-based) of the reference list.
    fn reference(&self, index: u16) -> String {
        match self.script.refs.get((index as usize).wrapping_sub(1)) {
            Some(ScriptRef::Form(f)) => (self.names.form)(*f).unwrap_or_else(|| f.to_string()),
            Some(ScriptRef::Local(l)) => self.local(*l),
            None => format!("ref{index}?"),
        }
    }

    fn command(&self, opcode: u16) -> String {
        self.tables
            .command(opcode)
            .map_or_else(|| format!("Op{opcode:04X}"), |c| c.name.clone())
    }

    fn value(&self, v: &Value) -> String {
        match v {
            Value::Int(i) => i.to_string(),
            Value::Float(f) => number(*f),
            Value::Global(i) | Value::FormValue(i) => self.reference(*i),
            Value::Local { index, .. } => self.local(*index as u32),
            Value::RefLocal {
                reference, index, ..
            } => {
                let variable = match self.script.refs.get((*reference as usize).wrapping_sub(1)) {
                    Some(ScriptRef::Form(f)) => (self.names.variable)(*f, *index as u32),
                    _ => None,
                };
                format!(
                    "{}.{}",
                    self.reference(*reference),
                    variable.unwrap_or_else(|| format!("var{index}"))
                )
            }
            Value::Call(c) => self.call(c),
        }
    }

    fn args(&self, args: &[Arg]) -> String {
        let mut out = String::new();
        for a in args {
            let text = match a {
                Arg::Form(i) => self.reference(*i),
                Arg::Value(v) => self.value(v),
                Arg::Str(s) => format!("\"{s}\""),
                Arg::Byte(b) if b.is_ascii_alphabetic() => (*b as char).to_string(),
                Arg::Byte(b) => b.to_string(),
                Arg::Code(c) => c.to_string(),
                Arg::Duration(d) => d.to_string(),
                Arg::Unparsed(bytes) => format!("<{} bytes>", bytes.len()),
                Arg::Extended(bytes) => format!("(<extender expression, {} bytes>)", bytes.len()),
                Arg::FunctionParams { params, .. } => format!(
                    "{{{}}}",
                    params
                        .iter()
                        .map(|(local, _)| self.local(u32::from(*local)))
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
                Arg::FormatVars(vars) => vars
                    .iter()
                    .map(|v| self.value(v))
                    .collect::<Vec<_>>()
                    .join(" "),
            };
            if !text.is_empty() {
                out.push(' ');
                out.push_str(&text);
            }
        }
        out
    }

    fn call(&self, c: &Call) -> String {
        let on =
            c.on.map_or_else(String::new, |r| format!("{}.", self.reference(r)));
        format!("{on}{}{}", self.command(c.opcode), self.args(&c.args))
    }
}

/// Print a float the way source usually has it: integers without a
/// fraction, everything else as the shortest text that reads back equal.
fn number(f: f64) -> String {
    if f.fract() == 0.0 && f.abs() < 1e15 {
        format!("{}", f as i64)
    } else {
        format!("{f}")
    }
}

/// Decode `script` into source-like lines.
pub fn listing(
    tables: &ExeTables,
    script: &EmbeddedScript,
    names: &Names<'_>,
) -> Result<Vec<Line>, ExprError> {
    let p = Printer {
        tables,
        script,
        names,
    };
    let name = |v: &Value| p.value(v);
    let mut lines = Vec::new();
    let mut depth = 0usize;
    for st in script.statements().map_err(|_| ExprError::BadFraming)? {
        if StatementOp::from_opcode(st.opcode) == Some(StatementOp::RefPrefix) {
            continue;
        }
        let stmt = decode_stmt(tables, st.opcode, st.ref_index, st.data)?;
        let (head, text) = match &stmt {
            Stmt::Begin { block, args, .. } => {
                let kind = tables
                    .block(*block)
                    .map_or_else(|| format!("Block{block}"), |b| b.name.clone());
                ("begin".to_string(), format!("Begin {kind}{}", p.args(args)))
            }
            Stmt::End => ("end".into(), "End".into()),
            Stmt::Set { target, expr } => (
                "set".into(),
                format!("set {} to {}", p.value(target), to_infix(expr, &name)),
            ),
            Stmt::If { expr, .. } => ("if".into(), format!("if {}", to_infix(expr, &name))),
            Stmt::ElseIf { expr, .. } => {
                ("elseif".into(), format!("elseif {}", to_infix(expr, &name)))
            }
            Stmt::While { expr, .. } => {
                ("while".into(), format!("while {}", to_infix(expr, &name)))
            }
            Stmt::Else { .. } => ("else".into(), "else".into()),
            Stmt::EndIf => ("endif".into(), "endif".into()),
            Stmt::EndWhile => ("endwhile".into(), "endwhile".into()),
            Stmt::Return => ("return".into(), "return".into()),
            Stmt::ScriptName => ("scn".into(), "scn".into()),
            Stmt::Declare(op) => {
                let word = StatementOp::from_opcode(*op).map_or("var", StatementOp::keyword);
                (word.to_string(), word.to_string())
            }
            Stmt::Call { on, opcode, args } => {
                let command = p.command(*opcode);
                let on = on.map_or_else(String::new, |r| format!("{}.", p.reference(r)));
                (
                    command.to_ascii_lowercase(),
                    format!("{on}{command}{}", p.args(args)),
                )
            }
        };
        if matches!(
            stmt,
            Stmt::End | Stmt::EndIf | Stmt::EndWhile | Stmt::Else { .. } | Stmt::ElseIf { .. }
        ) {
            depth = depth.saturating_sub(1);
        }
        lines.push(Line { depth, head, text });
        if matches!(
            stmt,
            Stmt::Begin { .. }
                | Stmt::If { .. }
                | Stmt::While { .. }
                | Stmt::Else { .. }
                | Stmt::ElseIf { .. }
        ) {
            depth += 1;
        }
    }
    Ok(lines)
}

/// The listing as text, indented with tabs like the game's own scripts.
pub fn disassemble(
    tables: &ExeTables,
    script: &EmbeddedScript,
    names: &Names<'_>,
) -> Result<String, ExprError> {
    let mut out = String::new();
    for line in listing(tables, script, names)? {
        for _ in 0..line.depth {
            out.push('\t');
        }
        out.push_str(&line.text);
        out.push('\n');
    }
    Ok(out)
}

/// The first word of each statement in a source text, lowercase: comments
/// (`;` outside strings), blank lines and variable declarations removed,
/// and any `Ref.` prefix dropped, to compare with [`Line::head`].
/// `scriptname` is given as `scn`.
pub fn source_lines(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in source.lines() {
        let mut in_string = false;
        let end = raw
            .char_indices()
            .find(|&(_, c)| {
                if c == '"' {
                    in_string = !in_string;
                }
                c == ';' && !in_string
            })
            .map_or(raw.len(), |(i, _)| i);
        let line = raw[..end].trim();
        let mut words = line
            .split(|c: char| c.is_whitespace() || c == ',' || c == '(')
            .filter(|w| !w.is_empty());
        let Some(mut word) = words.next() else {
            continue;
        };
        // `Ref.Command`: the command is what follows the last dot (also
        // when written `Ref. Command` or `.Command`, which the compiler
        // accepts), unless the word is a number such as `.5`.
        if let Some((before, after)) = word.rsplit_once('.') {
            if after.is_empty() {
                word = words.next().unwrap_or(word);
            } else if !after.starts_with(|c: char| c.is_ascii_digit()) || !before.is_empty() {
                word = after;
            }
        }
        let word = word.to_ascii_lowercase();
        match word.as_str() {
            "short" | "long" | "int" | "float" | "ref" | "reference" => {}
            "scriptname" => out.push("scn".into()),
            _ => out.push(word),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exe::{RawCommand, RawParam};
    use fnv_esm::script::{LocalVar, ScriptHeader};

    fn tables() -> ExeTables {
        let cmd = |op: u16, name: &str, params: Vec<RawParam>| RawCommand {
            opcode: op,
            name: name.into(),
            short_name: String::new(),
            needs_ref: false,
            params,
            has_condition_eval: false,
            parse_fn: 0,
            flags: 0,
        };
        let mut script: Vec<RawCommand> = (0..0x280u16)
            .map(|i| cmd(0x1000 + i, "Unnamed", vec![]))
            .collect();
        script[5] = cmd(0x1005, "Enable", vec![]);
        ExeTables {
            blocks: vec![cmd(0, "GameMode", vec![])],
            script,
            ..Default::default()
        }
    }

    fn stmt(op: u16, data: &[u8]) -> Vec<u8> {
        let mut v = op.to_le_bytes().to_vec();
        v.extend_from_slice(&(data.len() as u16).to_le_bytes());
        v.extend_from_slice(data);
        v
    }

    fn expr(tokens: &[u8]) -> Vec<u8> {
        let mut v = (tokens.len() as u16).to_le_bytes().to_vec();
        v.extend_from_slice(tokens);
        v
    }

    #[test]
    fn lists_blocks_sets_conditions_and_calls() {
        let mut code = stmt(0x1D, &[]);
        code.extend(stmt(0x10, &[0, 0, 0, 0, 0, 0]));
        // if Counter == 3
        let mut cond = vec![0, 0];
        cond.extend(expr(b" s\x01\x00 3 =="));
        code.extend(stmt(0x16, &cond));
        // set Counter to Counter + 1.5
        let mut set = b"s\x01\x00".to_vec();
        set.extend(expr(b" s\x01\x00 1.5 +"));
        code.extend(stmt(0x15, &set));
        // DocRef.Enable
        code.extend(stmt(0x1C, &[]));
        let len = code.len();
        code[len - 2..].copy_from_slice(&1u16.to_le_bytes());
        code.extend(stmt(0x1005, &[0, 0]));
        // set DocMitchellRef.bTalked to 1
        let mut set = b"r\x01\x00s\x04\x00".to_vec();
        set.extend(expr(b" 1"));
        code.extend(stmt(0x15, &set));
        code.extend(stmt(0x19, &[]));
        code.extend(stmt(0x11, &[]));
        let script = EmbeddedScript {
            header: ScriptHeader::parse(&[0; 20]).unwrap(),
            bytecode: code,
            source: None,
            locals: vec![LocalVar {
                index: 1,
                is_integer: true,
                name: "Counter".into(),
            }],
            refs: vec![ScriptRef::Form(FormId(0x104C0C))],
        };
        let form = |f: FormId| (f.0 == 0x104C0C).then(|| "DocMitchellRef".to_string());
        let variable =
            |f: FormId, i: u32| (f.0 == 0x104C0C && i == 4).then(|| "bTalked".to_string());
        let names = Names {
            form: &form,
            variable: &variable,
        };
        let text = disassemble(&tables(), &script, &names).unwrap();
        assert_eq!(
            text,
            "scn\nBegin GameMode\n\tif Counter == 3\n\t\tset Counter to Counter + 1.5\n\
             \t\tDocMitchellRef.Enable\n\t\tset DocMitchellRef.bTalked to 1\n\tendif\nEnd\n"
        );
        let heads: Vec<_> = listing(&tables(), &script, &names)
            .unwrap()
            .into_iter()
            .map(|l| l.head)
            .collect();
        assert_eq!(
            heads,
            ["scn", "begin", "if", "set", "enable", "set", "endif", "end"]
        );
        // Unknown forms print as their ID.
        let text = disassemble(&tables(), &script, &Names::NONE).unwrap();
        assert!(text.contains("00104C0C.Enable") && text.contains("00104C0C.var4"));
    }

    #[test]
    fn source_lines_skip_comments_and_declarations() {
        let src = "ScriptName Test ; a comment\n\nshort Counter\nref rTarget\n\
                   Begin GameMode\n\tif (Counter == 3) ; why\n\t\tset Counter to 1\n\
                   \t\tDocMitchellRef.Enable\n\t\tShowMessage \"a;b\" ; note\n\t\tset x to .5\n\
                   \t\tDocMitchellRef. Disable\n\t\t.Kill\n\tendif\n; only a comment\nEnd\n";
        assert_eq!(
            source_lines(src),
            [
                "scn",
                "begin",
                "if",
                "set",
                "enable",
                "showmessage",
                "set",
                "disable",
                "kill",
                "endif",
                "end"
            ]
        );
    }
}
