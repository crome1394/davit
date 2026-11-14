//! The small amount of XML `WebDAV` needs: request bodies read into a tree
//! with namespaces resolved, and escaping for what is written back.
//!
//! Document type declarations are refused outright and only the five
//! built-in entities and character references are understood, so a request
//! can neither define entities nor make the server read anything.

use std::collections::HashMap;
use std::rc::Rc;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

pub const DAV: &str = "DAV:";
pub const CARD: &str = "urn:ietf:params:xml:ns:carddav";
pub const CAL: &str = "urn:ietf:params:xml:ns:caldav";
pub const CS: &str = "http://calendarserver.org/ns/";
/// Apple's namespace, where clients keep a calendar's colour.
pub const APPLE: &str = "http://apple.com/ns/ical/";

const MAX_DEPTH: usize = 32;

#[derive(Debug, Default, Clone)]
pub struct Element {
    pub ns: String,
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
    pub text: String,
}

impl Element {
    pub fn is(&self, ns: &str, name: &str) -> bool {
        self.ns == ns && self.name == name
    }

    pub fn child(&self, ns: &str, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.is(ns, name))
    }

    pub fn all<'a>(&'a self, ns: &'a str, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.is(ns, name))
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

type Scope = HashMap<String, String>;

fn open(start: &BytesStart, scopes: &mut Vec<Rc<Scope>>) -> Result<Element, String> {
    let mut declared: Vec<(String, String)> = Vec::new();
    let mut attrs = Vec::new();
    for attr in start.attributes() {
        let attr = attr.map_err(|e| format!("bad attribute: {e}"))?;
        let key = attr.key.0.to_string();
        let value = attr.normalized_value(quick_xml::XmlVersion::Implicit1_0).map_err(|e| format!("bad attribute value: {e}"))?.into_owned();
        if key == "xmlns" {
            declared.push((String::new(), value));
        } else if let Some(prefix) = key.strip_prefix("xmlns:") {
            declared.push((prefix.to_string(), value));
        } else {
            // Attribute prefixes are dropped: DAV attributes have none.
            let local = key.rsplit(':').next().unwrap_or(&key).to_string();
            attrs.push((local, value));
        }
    }
    // An element that declares nothing shares its parent's namespaces; only
    // one that does gets a copy. (Copying for every element made a request
    // with many declarations and many elements quadratic.)
    let scope = match scopes.last() {
        Some(parent) if declared.is_empty() => Rc::clone(parent),
        parent => {
            let mut scope = parent.map(|p| Scope::clone(p)).unwrap_or_default();
            scope.extend(declared);
            Rc::new(scope)
        }
    };
    let full = start.name().0;
    let (prefix, local) = full.split_once(':').unwrap_or(("", full));
    let ns = scope.get(prefix).cloned().unwrap_or_default();
    scopes.push(scope);
    Ok(Element { ns, name: local.to_string(), attrs, ..Element::default() })
}

fn entity(name: &str) -> Result<char, String> {
    Ok(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        n => {
            let code = match n.strip_prefix("#x").or_else(|| n.strip_prefix("#X")) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => n.strip_prefix('#').and_then(|d| d.parse().ok()),
            };
            code.and_then(char::from_u32).ok_or_else(|| format!("unknown entity &{n};"))?
        }
    })
}

/// Parses a request body and returns its root element.
pub fn parse(body: &str) -> Result<Element, String> {
    let mut reader = Reader::from_str(body);
    let mut stack: Vec<Element> = Vec::new();
    let mut scopes: Vec<Rc<Scope>> = Vec::new();
    let mut root = None;
    loop {
        match reader.read_event().map_err(|e| format!("not well-formed XML: {e}"))? {
            Event::Start(s) => {
                if stack.len() >= MAX_DEPTH {
                    return Err("XML is nested too deeply".into());
                }
                stack.push(open(&s, &mut scopes)?);
            }
            Event::Empty(s) => {
                let el = open(&s, &mut scopes)?;
                scopes.pop();
                match stack.last_mut() {
                    Some(parent) => parent.children.push(el),
                    None => root = Some(el),
                }
            }
            Event::End(_) => {
                let el = stack.pop().ok_or("unexpected closing tag")?;
                scopes.pop();
                match stack.last_mut() {
                    Some(parent) => parent.children.push(el),
                    None => root = Some(el),
                }
            }
            Event::Text(t) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t.into_inner());
                }
            }
            Event::CData(t) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t.into_inner());
                }
            }
            Event::GeneralRef(r) => {
                let c = entity(&r.into_inner())?;
                if let Some(top) = stack.last_mut() {
                    top.text.push(c);
                }
            }
            Event::DocType(_) => return Err("document type declarations are not accepted".into()),
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err("XML ended early".into());
    }
    root.ok_or_else(|| "empty XML document".into())
}

/// Escapes text for element content or an attribute value.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // Control characters cannot appear in XML 1.0 at all.
            c if (c as u32) < 0x20 && !matches!(c, '\n' | '\r' | '\t') => {}
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
    out
}

/// Percent-encodes one path segment for an `href`.
pub fn encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'@') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn decode_path(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_namespaces_whatever_the_prefix() {
        let root = parse(
            r#"<?xml version="1.0"?><x:propfind xmlns:x="DAV:" xmlns="urn:ietf:params:xml:ns:carddav">
               <x:prop><x:getetag/><address-data/><y:getctag xmlns:y="http://calendarserver.org/ns/"/></x:prop></x:propfind>"#,
        )
        .unwrap();
        assert!(root.is(DAV, "propfind"));
        let prop = root.child(DAV, "prop").unwrap();
        assert!(prop.child(DAV, "getetag").is_some());
        assert!(prop.child(CARD, "address-data").is_some());
        assert!(prop.child(CS, "getctag").is_some());
    }

    #[test]
    fn namespaces_follow_scope() {
        let root = parse(r#"<a xmlns="DAV:"><b xmlns="urn:x"><c/></b><d/><p:e xmlns:p="urn:y"><p:f/><g/></p:e></a>"#).unwrap();
        let b = &root.children[0];
        assert!(b.is("urn:x", "b") && b.children[0].is("urn:x", "c"), "inherited from the parent");
        assert!(root.children[1].is(DAV, "d"), "and not leaked to a sibling");
        let e = &root.children[2];
        assert!(e.is("urn:y", "e") && e.children[0].is("urn:y", "f") && e.children[1].is(DAV, "g"));
    }

    #[test]
    fn reads_text_entities_and_attributes() {
        let root = parse(r#"<a xmlns="DAV:"><href>/x/a&amp;b%20c&#33;.vcf</href><m name="FN" q="1&lt;2"/></a>"#).unwrap();
        assert_eq!(root.child(DAV, "href").unwrap().text, "/x/a&b%20c!.vcf");
        assert_eq!(root.child(DAV, "m").unwrap().attr("q"), Some("1<2"));
    }

    #[test]
    fn refuses_doctype_and_garbage() {
        assert!(parse(r#"<!DOCTYPE a [<!ENTITY x SYSTEM "file:///etc/passwd">]><a>&x;</a>"#).is_err());
        assert!(parse("<a><b></a>").is_err());
        assert!(parse("").is_err());
        assert!(parse(&format!("{}x{}", "<a>".repeat(40), "</a>".repeat(40))).is_err());
        assert!(parse("<a>&bogus;</a>").is_err());
    }

    #[test]
    fn escapes_and_paths() {
        assert_eq!(esc("a<b>&\"c\u{1}"), "a&lt;b&gt;&amp;&quot;c");
        assert_eq!(encode_segment("a b/ü.vcf"), "a%20b%2F%C3%BC.vcf");
        assert_eq!(decode_path("a%20b%2F%C3%BC.vcf").unwrap(), "a b/ü.vcf");
        assert!(decode_path("%zz").is_none());
    }
}
