//! A small XML reader: enough of XML 1.0 for configuration files written
//! by hand and by tools (the SMP physics files, their fallback lists).
//!
//! It reads elements, attributes (single or double quoted), text,
//! comments, CDATA sections, processing instructions and the document
//! type declaration (skipped), and the five predefined entities plus
//! numeric character references. Text and attribute values are decoded
//! as UTF-8 (invalid bytes become U+FFFD); a byte-order mark is skipped.
//! Namespaces are not interpreted: a prefixed name keeps its prefix.
//!
//! Malformed input is an error with the byte offset where it was found,
//! never a panic. Elements nest at most [`MAX_DEPTH`] deep.

use std::fmt;

/// How deep elements may nest before the document is refused.
pub const MAX_DEPTH: usize = 256;

/// An element: its name, attributes in document order, and children.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Element {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub children: Vec<Node>,
}

/// What an element contains.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Element(Element),
    /// Character data (entities decoded, CDATA included as is).
    Text(String),
}

impl Element {
    /// An attribute's value, by exact name.
    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// The child elements, in order.
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    /// All text directly inside the element, joined, trimmed.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for n in &self.children {
            if let Node::Text(t) = n {
                out.push_str(t);
            }
        }
        out.trim().to_string()
    }
}

/// Why a document could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// Byte offset in the input.
    pub at: usize,
    pub what: &'static str,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "XML error at byte {}: {}", self.at, self.what)
    }
}

impl std::error::Error for Error {}

/// Read a document: its root element.
pub fn parse(input: &[u8]) -> Result<Element, Error> {
    let input = input.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(input);
    let mut r = Reader { d: input, p: 0 };
    r.misc()?;
    if r.peek() != Some(b'<') {
        return Err(r.error("no root element"));
    }
    let root = r.element(0)?;
    r.misc()?;
    if r.p < r.d.len() {
        return Err(r.error("content after the root element"));
    }
    Ok(root)
}

struct Reader<'a> {
    d: &'a [u8],
    p: usize,
}

fn is_name_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b':' || b >= 0x80
}

fn is_name(b: u8) -> bool {
    is_name_start(b) || b.is_ascii_digit() || b == b'-' || b == b'.'
}

impl Reader<'_> {
    fn error(&self, what: &'static str) -> Error {
        Error { at: self.p, what }
    }

    fn peek(&self) -> Option<u8> {
        self.d.get(self.p).copied()
    }

    fn starts(&self, s: &[u8]) -> bool {
        self.d.get(self.p..).is_some_and(|rest| rest.starts_with(s))
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(|b| b.is_ascii_whitespace()) {
            self.p += 1;
        }
    }

    /// Skip past the next `end`, or fail.
    fn skip_past(&mut self, end: &[u8], what: &'static str) -> Result<&[u8], Error> {
        let start = self.p;
        let rest = self.d.get(start..).unwrap_or_default();
        match rest.windows(end.len()).position(|w| w == end) {
            Some(i) => {
                self.p = start + i + end.len();
                Ok(&rest[..i])
            }
            None => Err(self.error(what)),
        }
    }

    /// Comments, processing instructions, the doctype and space between
    /// top-level items.
    fn misc(&mut self) -> Result<(), Error> {
        loop {
            self.skip_space();
            if self.starts(b"<?") {
                self.skip_past(b"?>", "unterminated processing instruction")?;
            } else if self.starts(b"<!--") {
                self.skip_past(b"-->", "unterminated comment")?;
            } else if self.starts(b"<!DOCTYPE") {
                self.doctype()?;
            } else {
                return Ok(());
            }
        }
    }

    /// A document type declaration, with any internal subset in brackets.
    fn doctype(&mut self) -> Result<(), Error> {
        let mut depth = 0usize;
        while let Some(b) = self.peek() {
            self.p += 1;
            match b {
                b'[' => depth += 1,
                b']' => depth = depth.saturating_sub(1),
                b'>' if depth == 0 => return Ok(()),
                _ => {}
            }
        }
        Err(self.error("unterminated document type declaration"))
    }

    fn name(&mut self) -> Result<String, Error> {
        let start = self.p;
        if !self.peek().is_some_and(is_name_start) {
            return Err(self.error("expected a name"));
        }
        while self.peek().is_some_and(is_name) {
            self.p += 1;
        }
        Ok(String::from_utf8_lossy(&self.d[start..self.p]).into_owned())
    }

    /// An element starting at `<`.
    fn element(&mut self, depth: usize) -> Result<Element, Error> {
        if depth >= MAX_DEPTH {
            return Err(self.error("elements nest too deep"));
        }
        self.p += 1; // '<'
        let name = self.name()?;
        let mut element = Element {
            name,
            ..Default::default()
        };
        loop {
            self.skip_space();
            match self.peek() {
                Some(b'/') => {
                    if !self.starts(b"/>") {
                        return Err(self.error("expected '/>'"));
                    }
                    self.p += 2;
                    return Ok(element);
                }
                Some(b'>') => {
                    self.p += 1;
                    break;
                }
                Some(_) => {
                    let key = self.name()?;
                    self.skip_space();
                    if self.peek() != Some(b'=') {
                        return Err(self.error("expected '=' after an attribute name"));
                    }
                    self.p += 1;
                    self.skip_space();
                    let quote = match self.peek() {
                        Some(q @ (b'"' | b'\'')) => q,
                        _ => return Err(self.error("expected a quoted attribute value")),
                    };
                    self.p += 1;
                    let at = self.p;
                    let raw = self.skip_past(&[quote], "unterminated attribute value")?;
                    let value = decode(raw, at)?;
                    element.attributes.push((key, value));
                }
                None => return Err(self.error("unterminated start tag")),
            }
        }
        // Content up to the matching end tag.
        loop {
            if self.starts(b"</") {
                self.p += 2;
                let end = self.name()?;
                if end != element.name {
                    return Err(self.error("end tag does not match its start tag"));
                }
                self.skip_space();
                if self.peek() != Some(b'>') {
                    return Err(self.error("expected '>' to close the end tag"));
                }
                self.p += 1;
                return Ok(element);
            } else if self.starts(b"<!--") {
                self.skip_past(b"-->", "unterminated comment")?;
            } else if self.starts(b"<![CDATA[") {
                self.p += 9;
                let raw = self.skip_past(b"]]>", "unterminated CDATA section")?;
                push_text(&mut element, String::from_utf8_lossy(raw).into_owned());
            } else if self.starts(b"<?") {
                self.skip_past(b"?>", "unterminated processing instruction")?;
            } else if self.peek() == Some(b'<') {
                let child = self.element(depth + 1)?;
                element.children.push(Node::Element(child));
            } else if self.peek().is_some() {
                let start = self.p;
                let rest = &self.d[start..];
                let len = rest.iter().position(|&b| b == b'<').unwrap_or(rest.len());
                self.p = start + len;
                push_text(&mut element, decode(&rest[..len], start)?);
            } else {
                return Err(self.error("unterminated element"));
            }
        }
    }
}

/// Append text, merging with text just before it.
fn push_text(element: &mut Element, text: String) {
    if text.is_empty() {
        return;
    }
    match element.children.last_mut() {
        Some(Node::Text(t)) => t.push_str(&text),
        _ => element.children.push(Node::Text(text)),
    }
}

/// Text with entity and character references decoded; `at` is where it
/// starts in the input, for errors.
fn decode(raw: &[u8], at: usize) -> Result<String, Error> {
    let text = String::from_utf8_lossy(raw);
    if !text.contains('&') {
        return Ok(text.into_owned());
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_ref();
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let end = after.find(';').ok_or(Error {
            at,
            what: "unterminated entity reference",
        })?;
        let entity = &after[..end];
        let c = match entity {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => {
                let number = if let Some(hex) = entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    entity.strip_prefix('#').and_then(|d| d.parse().ok())
                };
                number.and_then(char::from_u32)
            }
        };
        out.push(c.ok_or(Error {
            at,
            what: "unknown entity reference",
        })?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
        <!-- a comment -->\n\
        <!DOCTYPE system [ <!ENTITY x \"y\"> ]>\n\
        <system xmlns:xsi='http://example.org'>\n\
          <bone-default><mass>1,5</mass></bone-default>\n\
          <bone name=\"Cape &amp; Hood\"><!-- c --><mass>0</mass></bone>\n\
          <generic-constraint bodyA=\"A\" bodyB=\"B\">\n\
            <linearStiffness x=\"1\" y=\"2\" z=\"3\"/>\n\
          </generic-constraint>\n\
          <note><![CDATA[<raw> & text]]> and &#65;&#x42;</note>\n\
        </system>\n";

    #[test]
    fn reads_elements_attributes_and_text() {
        let root = parse(SAMPLE.as_bytes()).unwrap();
        assert_eq!(root.name, "system");
        assert_eq!(root.attribute("xmlns:xsi"), Some("http://example.org"));
        let kids: Vec<&Element> = root.elements().collect();
        assert_eq!(
            kids.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            ["bone-default", "bone", "generic-constraint", "note"]
        );
        assert_eq!(kids[0].elements().next().unwrap().text(), "1,5");
        assert_eq!(kids[1].attribute("name"), Some("Cape & Hood"));
        let stiffness = kids[2].elements().next().unwrap();
        assert_eq!(
            (stiffness.attribute("x"), stiffness.attribute("z")),
            (Some("1"), Some("3"))
        );
        assert_eq!(kids[3].text(), "<raw> & text and AB");
    }

    #[test]
    fn malformed_documents_are_errors() {
        for bad in [
            "",
            "text",
            "<a>",
            "<a></b>",
            "<a b=c/>",
            "<a b='1/>",
            "<a>&nope;</a>",
            "<a>&amp</a>",
            "<a/><b/>",
            "<a><!-- x</a>",
            "<1a/>",
        ] {
            assert!(parse(bad.as_bytes()).is_err(), "{bad:?}");
        }
        let deep = "<a>".repeat(MAX_DEPTH + 1);
        assert!(parse(deep.as_bytes()).is_err());
    }

    #[test]
    fn corrupted_documents_never_panic() {
        fnv_testkit::fuzz(0x5A1, 20_000, &[SAMPLE.as_bytes().to_vec()], |d| {
            if let Ok(root) = parse(&d) {
                let _ = root.text();
                for e in root.elements() {
                    let _ = e.attribute("name");
                }
            }
        });
    }
}
