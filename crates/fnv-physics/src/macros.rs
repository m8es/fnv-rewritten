//! Expanding the format's macros before a physics file is read, so the
//! result is as if it had been written out by hand.
//!
//! * `<pattern-default name="…">` (alone or inside `<patterns>`) defines a
//!   macro: `<param name="…" default="…"/>` parameters (one without a
//!   default is required) and a `<body>`.
//! * `<pattern name="…" param="value" …/>` expands that body with the
//!   values given (and defaults for the rest). A macro may use another;
//!   one that comes back to itself is an error.
//! * `<repeat var="i" count="N" from="K">` emits its contents once for each
//!   `i` from K (default 0) to K+N-1.
//! * `${name}`, `${name+N}` and `${name-N}` in attribute values and text
//!   stand for a parameter or loop counter, with whole-number arithmetic
//!   for counters.
//!
//! Text counts as an element towards the limit.
//!
//! An error (an unknown name, arithmetic on something that is not a
//! number, a missing required parameter, a loop) drops the element that
//! has it and is reported. One repeat makes at most [`MAX_REPEAT`] copies,
//! a whole file at most [`MAX_ELEMENTS`] elements; past that the rest is
//! dropped and reported.

use crate::xml::{Element, Node};
use std::collections::HashMap;

/// Most copies one `<repeat>` makes.
pub const MAX_REPEAT: i64 = 10_000;
/// Most elements a file expands to.
pub const MAX_ELEMENTS: usize = 50_000;

struct Pattern<'a> {
    /// (name, default).
    params: Vec<(String, Option<String>)>,
    body: &'a Element,
}

struct Expander<'a> {
    patterns: HashMap<String, Pattern<'a>>,
    warnings: Vec<String>,
    made: usize,
    /// Whether the element limit was reached (reported once).
    capped: bool,
    /// Patterns being expanded, to catch loops.
    stack: Vec<String>,
}

/// `root` with its macros expanded, and what went wrong.
pub fn expand(root: &Element) -> (Element, Vec<String>) {
    let mut x = Expander {
        patterns: HashMap::new(),
        warnings: Vec::new(),
        made: 0,
        capped: false,
        stack: Vec::new(),
    };
    x.collect(root);
    let mut out = Element {
        name: root.name.clone(),
        attributes: root.attributes.clone(),
        children: Vec::new(),
    };
    x.children(root, &HashMap::new(), &mut out.children);
    (out, x.warnings)
}

impl<'a> Expander<'a> {
    fn collect(&mut self, parent: &'a Element) {
        for e in parent.elements() {
            match e.name.as_str() {
                "patterns" => self.collect(e),
                "pattern-default" => {
                    let Some(name) = e.attribute("name") else {
                        self.warnings
                            .push("<pattern-default> without a name".into());
                        continue;
                    };
                    let Some(body) = e.elements().find(|c| c.name == "body") else {
                        self.warnings
                            .push(format!("pattern {name:?} has no <body>"));
                        continue;
                    };
                    let params = e
                        .elements()
                        .filter(|p| p.name == "param")
                        .filter_map(|p| {
                            Some((
                                p.attribute("name")?.to_string(),
                                p.attribute("default").map(str::to_string),
                            ))
                        })
                        .collect();
                    self.patterns
                        .insert(name.to_string(), Pattern { params, body });
                }
                _ => {}
            }
        }
    }

    /// Expand `parent`'s children with `env` into `out`.
    fn children(&mut self, parent: &Element, env: &HashMap<String, String>, out: &mut Vec<Node>) {
        for node in &parent.children {
            if self.made >= MAX_ELEMENTS {
                if !self.capped {
                    self.capped = true;
                    self.warnings.push(format!(
                        "more than {MAX_ELEMENTS} elements; the rest dropped"
                    ));
                }
                return;
            }
            match node {
                Node::Text(t) => match substitute(t, env) {
                    Ok(t) => {
                        self.made += 1;
                        out.push(Node::Text(t));
                    }
                    Err(e) => self.warnings.push(e),
                },
                Node::Element(e) => self.element(e, env, out),
            }
        }
    }

    fn element(&mut self, e: &Element, env: &HashMap<String, String>, out: &mut Vec<Node>) {
        match e.name.as_str() {
            "patterns" | "pattern-default" => {}
            "repeat" => self.repeat(e, env, out),
            "pattern" => self.pattern(e, env, out),
            _ => {
                let mut attributes = Vec::with_capacity(e.attributes.len());
                for (k, v) in &e.attributes {
                    match substitute(v, env) {
                        Ok(v) => attributes.push((k.clone(), v)),
                        Err(err) => {
                            self.warnings.push(err);
                            return;
                        }
                    }
                }
                let mut copy = Element {
                    name: e.name.clone(),
                    attributes,
                    children: Vec::new(),
                };
                self.made += 1;
                self.children(e, env, &mut copy.children);
                out.push(Node::Element(copy));
            }
        }
    }

    fn repeat(&mut self, e: &Element, env: &HashMap<String, String>, out: &mut Vec<Node>) {
        let value = |key: &str, default: Option<i64>| -> Result<i64, String> {
            match e.attribute(key) {
                Some(v) => {
                    let v = substitute(v, env)?;
                    v.trim()
                        .parse::<i64>()
                        .map_err(|_| format!("<repeat> {key}={v:?} is not a whole number"))
                }
                None => default.ok_or(format!("<repeat> without {key}")),
            }
        };
        let (Some(var), Ok(count), Ok(from)) = (
            e.attribute("var"),
            value("count", None),
            value("from", Some(0)),
        ) else {
            self.warnings
                .push("<repeat> needs var and whole-number count and from".into());
            return;
        };
        if count > MAX_REPEAT {
            self.warnings
                .push(format!("<repeat> of {count} copies; at most {MAX_REPEAT}"));
            return;
        }
        for i in from..from.saturating_add(count.max(0)) {
            if self.made >= MAX_ELEMENTS {
                return;
            }
            let mut inner = env.clone();
            inner.insert(var.to_string(), i.to_string());
            self.children(e, &inner, out);
        }
    }

    fn pattern(&mut self, e: &Element, env: &HashMap<String, String>, out: &mut Vec<Node>) {
        let Some(name) = e.attribute("name") else {
            self.warnings.push("<pattern> without a name".into());
            return;
        };
        if self.stack.iter().any(|n| n == name) {
            self.warnings
                .push(format!("pattern {name:?} uses itself; not expanded"));
            return;
        }
        let Some(p) = self.patterns.get(name) else {
            self.warnings.push(format!("no pattern named {name:?}"));
            return;
        };
        let (params, body) = (p.params.clone(), p.body);
        let mut inner = HashMap::new();
        for (param, default) in &params {
            let given = e.attribute(param).map(|v| substitute(v, env));
            match (given, default) {
                (Some(Ok(v)), _) => {
                    inner.insert(param.clone(), v);
                }
                (Some(Err(err)), _) => {
                    self.warnings.push(err);
                    return;
                }
                (None, Some(d)) => {
                    inner.insert(param.clone(), d.clone());
                }
                (None, None) => {
                    self.warnings.push(format!(
                        "pattern {name:?}: required parameter {param:?} missing"
                    ));
                    return;
                }
            }
        }
        self.stack.push(name.to_string());
        self.children(body, &inner, out);
        self.stack.pop();
    }
}

/// `text` with every `${…}` replaced.
fn substitute(text: &str, env: &HashMap<String, String>) -> Result<String, String> {
    if !text.contains("${") {
        return Ok(text.to_string());
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after
            .find('}')
            .ok_or_else(|| format!("unterminated ${{ in {text:?}"))?;
        out.push_str(&evaluate(after[..end].trim(), env)?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// `name`, `name+N` or `name-N`.
fn evaluate(expr: &str, env: &HashMap<String, String>) -> Result<String, String> {
    let split = expr
        .char_indices()
        .skip(1)
        .find(|(_, c)| *c == '+' || *c == '-')
        .map(|(i, _)| i);
    let (name, offset) = match split {
        Some(i) => {
            let n: i64 = expr[i + 1..]
                .trim()
                .parse()
                .map_err(|_| format!("bad arithmetic in ${{{expr}}}"))?;
            let n = if expr.as_bytes()[i] == b'-' { -n } else { n };
            (expr[..i].trim(), Some(n))
        }
        None => (expr, None),
    };
    let value = env
        .get(name)
        .ok_or_else(|| format!("unknown name {name:?} in ${{{expr}}}"))?;
    match offset {
        None => Ok(value.clone()),
        Some(n) => {
            let v: i64 = value
                .trim()
                .parse()
                .map_err(|_| format!("{name:?} is not a number in ${{{expr}}}"))?;
            Ok(v.saturating_add(n).to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(e: &Element) -> Vec<String> {
        e.elements()
            .map(|c| format!("{}:{}", c.name, c.attribute("name").unwrap_or("")))
            .collect()
    }

    #[test]
    fn patterns_and_repeats_expand() {
        let root = crate::xml::parse(
            br#"<system>
              <patterns>
                <pattern-default name="chain">
                  <param name="prefix"/>
                  <param name="n" default="2"/>
                  <body>
                    <repeat var="i" count="${n}" from="1">
                      <bone name="${prefix}${i}"><mass>${i}</mass></bone>
                      <generic-constraint bodyA="${prefix}${i-1}" bodyB="${prefix}${i}"/>
                    </repeat>
                  </body>
                </pattern-default>
              </patterns>
              <pattern name="chain" prefix="Cape" n="3"/>
              <pattern name="chain" prefix="Hair"/>
              <pattern name="chain"/>
              <pattern name="nothing"/>
              <bone name="Plain"/>
            </system>"#,
        )
        .unwrap();
        let (out, warnings) = expand(&root);
        assert_eq!(
            names(&out),
            [
                "bone:Cape1",
                "generic-constraint:",
                "bone:Cape2",
                "generic-constraint:",
                "bone:Cape3",
                "generic-constraint:",
                "bone:Hair1",
                "generic-constraint:",
                "bone:Hair2",
                "generic-constraint:",
                "bone:Plain",
            ]
        );
        let first_link = out.elements().nth(1).unwrap();
        assert_eq!(first_link.attribute("bodyA"), Some("Cape0"));
        assert_eq!(
            out.elements()
                .nth(4)
                .unwrap()
                .elements()
                .next()
                .unwrap()
                .text(),
            "3"
        );
        assert_eq!(warnings.len(), 2, "{warnings:?}");
    }

    #[test]
    fn loops_and_bad_names_are_reported() {
        let root = crate::xml::parse(
            br#"<system>
              <pattern-default name="me"><body><pattern name="me"/></body></pattern-default>
              <pattern name="me"/>
              <bone name="${nope}"/>
              <repeat var="i" count="x"><bone/></repeat>
              <repeat var="i" count="20000"><bone/></repeat>
              <bone name="${i+}"/>
            </system>"#,
        )
        .unwrap();
        let (out, warnings) = expand(&root);
        assert_eq!(out.elements().count(), 0);
        assert_eq!(warnings.len(), 5, "{warnings:?}");
    }

    #[test]
    fn corrupted_macros_never_panic() {
        let sample = br#"<system><pattern-default name="p"><param name="a" default="1"/>
            <body><repeat var="i" count="${a+2}"><bone name="b${i-1}">${a}</bone></repeat></body>
            </pattern-default><pattern name="p" a="2"/></system>"#;
        fnv_testkit::fuzz(0x5A3, 10_000, &[sample.to_vec()], |d| {
            if let Ok(root) = crate::xml::parse(&d) {
                let _ = expand(&root);
            }
        });
    }
}
