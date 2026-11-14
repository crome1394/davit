//! vCard text: parsing into properties and writing back out.
//!
//! The rule that keeps contacts from degrading: a property that nobody
//! changed is written back with exactly the bytes it arrived with (`raw`).
//! Only a property that was edited is formatted afresh.

use std::fmt::Write as _;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    /// Upper-case name, e.g. `TYPE`.
    pub name: String,
    pub values: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Prop {
    /// The `item1` in `item1.EMAIL`.
    pub group: Option<String>,
    /// Upper-case name, e.g. `EMAIL`.
    pub name: String,
    pub params: Vec<Param>,
    /// The value as written (still escaped), unfolded.
    pub value: String,
    /// The original lines, kept while the property is unchanged.
    raw: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct VCard {
    /// Everything between `BEGIN:VCARD` and `END:VCARD`.
    pub props: Vec<Prop>,
}

impl Prop {
    pub fn new(name: &str, value: impl Into<String>) -> Self {
        Self {
            group: None,
            name: name.to_ascii_uppercase(),
            params: Vec::new(),
            value: value.into(),
            raw: None,
        }
    }

    pub fn with_group(mut self, group: Option<String>) -> Self {
        self.group = group;
        self
    }

    pub fn with_param(mut self, name: &str, value: &str) -> Self {
        self.params.push(Param {
            name: name.to_ascii_uppercase(),
            values: vec![value.to_string()],
        });
        self
    }

    /// Call after changing any field, so the property is written afresh.
    pub fn touch(&mut self) {
        self.raw = None;
    }

    pub fn set_value(&mut self, value: impl Into<String>) {
        let value = value.into();
        if value != self.value {
            self.value = value;
            self.raw = None;
        }
    }

    pub fn param(&self, name: &str) -> Option<&Param> {
        self.params.iter().find(|p| p.name == name)
    }

    /// All `TYPE` values, lower-cased. Covers `TYPE=a,b`, repeated `TYPE=`
    /// and the bare vCard 2.1 form (`TEL;CELL`).
    pub fn types(&self) -> Vec<String> {
        self.params
            .iter()
            .filter(|p| p.name == "TYPE")
            .flat_map(|p| p.values.iter())
            .flat_map(|v| v.split(','))
            .map(|v| v.trim().to_ascii_lowercase())
            .filter(|v| !v.is_empty())
            .collect()
    }

    /// Replaces the `TYPE` values, keeping every other parameter.
    pub fn set_types(&mut self, types: &[String]) {
        let at = self.params.iter().position(|p| p.name == "TYPE");
        self.params.retain(|p| p.name != "TYPE");
        if !types.is_empty() {
            let param = Param {
                name: "TYPE".into(),
                values: types.to_vec(),
            };
            let at = at.unwrap_or(self.params.len()).min(self.params.len());
            self.params.insert(at, param);
        }
        self.raw = None;
    }

    /// Writes the property as one (folded) line: its original bytes if it
    /// was not changed.
    pub(crate) fn write(&self, out: &mut String) {
        if let Some(raw) = &self.raw {
            out.push_str(raw);
            out.push_str("\r\n");
            return;
        }
        let mut line = String::new();
        if let Some(g) = &self.group {
            line.push_str(g);
            line.push('.');
        }
        line.push_str(&self.name);
        for p in &self.params {
            line.push(';');
            line.push_str(&p.name);
            line.push('=');
            for (i, v) in p.values.iter().enumerate() {
                if i > 0 {
                    line.push(',');
                }
                line.push_str(&encode_param(v));
            }
        }
        line.push(':');
        line.push_str(&self.value);
        fold_into(&line, out);
    }
}

/// Parameter values: quoted when they hold `:;,`, with RFC 6868 `^` escapes.
fn encode_param(v: &str) -> String {
    let mut s = String::with_capacity(v.len());
    for c in v.chars() {
        match c {
            '^' => s.push_str("^^"),
            '\n' => s.push_str("^n"),
            '"' => s.push_str("^'"),
            c => s.push(c),
        }
    }
    if s.contains([':', ';', ',']) {
        format!("\"{s}\"")
    } else {
        s
    }
}

fn decode_param(v: &str) -> String {
    if !v.contains('^') {
        return v.to_string();
    }
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '^' {
            match chars.peek() {
                Some('^') => {
                    out.push('^');
                    chars.next();
                }
                Some('n') => {
                    out.push('\n');
                    chars.next();
                }
                Some('\'') => {
                    out.push('"');
                    chars.next();
                }
                _ => out.push('^'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Writes one logical line folded at 75 bytes, never splitting a character.
fn fold_into(line: &str, out: &mut String) {
    let mut width = 0;
    for c in line.chars() {
        let len = c.len_utf8();
        if width + len > 75 {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(c);
        width += len;
    }
    out.push_str("\r\n");
}

impl VCard {
    pub fn new(version: &str) -> Self {
        Self {
            props: vec![Prop::new("VERSION", version)],
        }
    }

    pub fn to_text(&self) -> String {
        let mut out = String::from("BEGIN:VCARD\r\n");
        for p in &self.props {
            p.write(&mut out);
        }
        out.push_str("END:VCARD\r\n");
        out
    }

    pub fn get(&self, name: &str) -> Option<&Prop> {
        self.props.iter().find(|p| p.name == name)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Prop> + 'a {
        self.props.iter().filter(move |p| p.name == name)
    }

    pub fn value(&self, name: &str) -> Option<&str> {
        self.get(name).map(|p| p.value.as_str())
    }

    /// The first property's value as plain text.
    pub fn text(&self, name: &str) -> String {
        self.value(name).map(unescape).unwrap_or_default()
    }

    pub fn version(&self) -> &str {
        self.value("VERSION").map_or("3.0", str::trim)
    }

    pub fn is_v4(&self) -> bool {
        self.version().starts_with('4')
    }

    pub fn uid(&self) -> Option<String> {
        self.value("UID")
            .map(|v| unescape(v).trim().to_string())
            .filter(|v| !v.is_empty())
    }

    /// Sets a property that may appear once: replaces the first one, removes
    /// it when `value` is `None`, appends when missing. Unchanged values are
    /// left alone.
    pub fn set_single(&mut self, name: &str, value: Option<String>) {
        let at = self.props.iter().position(|p| p.name == name);
        match (at, value) {
            (Some(i), Some(v)) => self.props[i].set_value(v),
            (Some(_), None) => self.props.retain(|p| p.name != name),
            (None, Some(v)) => self.props.push(Prop::new(name, v)),
            (None, None) => {}
        }
    }

    pub fn remove_all(&mut self, name: &str) {
        self.props.retain(|p| p.name != name);
    }

    /// A group name (`item3`) no property uses yet.
    pub fn free_group(&self) -> String {
        let mut n = 1;
        loop {
            let name = format!("item{n}");
            if !self
                .props
                .iter()
                .any(|p| p.group.as_deref().is_some_and(|g| g.eq_ignore_ascii_case(&name)))
            {
                return name;
            }
            n += 1;
        }
    }

    /// The `X-ABLabel` that shares a group with property `idx`.
    pub fn label_of(&self, idx: usize) -> Option<(usize, String)> {
        let group = self.props.get(idx)?.group.as_deref()?;
        self.props.iter().enumerate().find_map(|(i, p)| {
            (p.name == "X-ABLABEL"
                && p.group.as_deref().is_some_and(|g| g.eq_ignore_ascii_case(group)))
            .then(|| (i, unescape(&p.value)))
        })
    }

    /// True when it describes a group of contacts, not a person.
    pub fn is_group(&self) -> bool {
        ["KIND", "X-ADDRESSBOOKSERVER-KIND"]
            .iter()
            .any(|n| self.value(n).is_some_and(|v| v.trim().eq_ignore_ascii_case("group")))
    }

    /// UIDs listed as members of a group card.
    pub fn members(&self) -> Vec<String> {
        self.props
            .iter()
            .filter(|p| p.name == "MEMBER" || p.name == "X-ADDRESSBOOKSERVER-MEMBER")
            .map(|p| member_uid(&p.value))
            .collect()
    }
}

/// `urn:uuid:abc` → `abc`.
pub fn member_uid(value: &str) -> String {
    let v = value.trim();
    let lower = v.to_ascii_lowercase();
    if lower.starts_with("urn:uuid:") {
        v[9..].to_string()
    } else {
        v.to_string()
    }
}

/// Plain text → value text.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ',' => out.push_str("\\,"),
            ';' => out.push_str("\\;"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// Value text → plain text.
pub fn unescape(s: &str) -> String {
    if !s.contains('\\') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Splits on `sep` where it is not escaped; the parts are unescaped.
pub fn split(value: &str, sep: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n' | 'N') => cur.push('\n'),
                Some(other) => cur.push(other),
                None => cur.push('\\'),
            }
        } else if c == sep {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    parts.push(cur);
    parts
}

/// Joins plain-text parts into a structured value (`N`, `ADR`, `ORG`).
pub fn join(parts: &[String], sep: char) -> String {
    let mut out = String::new();
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            out.push(sep);
        }
        out.push_str(&escape(p));
    }
    out
}

#[derive(Debug)]
pub struct ParseError(pub String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ParseError {}

/// Parses text holding exactly one vCard (what a `CardDAV` client uploads).
pub fn parse_one(text: &str) -> Result<VCard, ParseError> {
    let mut cards = parse_all(text)?;
    match cards.len() {
        1 => Ok(cards.remove(0)),
        0 => Err(ParseError("no vCard found".into())),
        n => Err(ParseError(format!("expected one vCard, found {n}"))),
    }
}

/// Parses every vCard in a file. Cards that cannot be read are an error:
/// an import reports them, it does not skip silently.
pub fn parse_all(text: &str) -> Result<Vec<VCard>, ParseError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let physical: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    let mut cards = Vec::new();
    let mut current: Option<VCard> = None;
    let mut depth = 0usize;
    let mut i = 0;
    while i < physical.len() {
        let first = physical[i];
        i += 1;
        if first.trim().is_empty() {
            continue;
        }
        let mut logical = first.to_string();
        let mut raw = first.to_string();
        // vCard 2.1 quoted-printable: a trailing `=` continues the line.
        let qp = is_quoted_printable(first);
        if qp {
            while logical.ends_with('=') && i < physical.len() {
                logical.pop();
                logical.push_str(physical[i]);
                raw.push_str("\r\n");
                raw.push_str(physical[i]);
                i += 1;
            }
        }
        // Folding: a line starting with a space or tab continues the last.
        while i < physical.len() && physical[i].starts_with([' ', '\t']) {
            logical.push_str(&physical[i][1..]);
            raw.push_str("\r\n");
            raw.push_str(physical[i]);
            i += 1;
        }
        let Some(mut prop) = parse_line(&logical) else {
            if current.is_some() {
                return Err(ParseError(format!("unreadable line: {}", clip(&logical))));
            }
            continue;
        };
        prop.raw = Some(raw);
        let bare = prop.group.is_none();
        if bare && prop.name == "BEGIN" && prop.value.trim().eq_ignore_ascii_case("VCARD") {
            depth += 1;
            if depth == 1 {
                current = Some(VCard::default());
                continue;
            }
        } else if bare && prop.name == "END" && prop.value.trim().eq_ignore_ascii_case("VCARD") {
            if depth == 0 {
                return Err(ParseError("END:VCARD without BEGIN:VCARD".into()));
            }
            depth -= 1;
            if depth == 0 {
                cards.extend(current.take());
                continue;
            }
        }
        if let Some(card) = current.as_mut() {
            card.props.push(prop);
        }
    }
    if current.is_some() {
        return Err(ParseError("vCard is missing END:VCARD".into()));
    }
    Ok(cards)
}

/// Reads text as a plain list of properties, folded lines joined, each
/// keeping its original bytes. This is the line format vCard shares with
/// iCalendar; what the lines mean (`BEGIN`, `END`, nesting) is left to the
/// caller. A line that is not a property is an error.
pub fn content_lines(text: &str) -> Result<Vec<Prop>, ParseError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let physical: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    let mut props = Vec::new();
    let mut i = 0;
    while i < physical.len() {
        let first = physical[i];
        i += 1;
        if first.trim().is_empty() {
            continue;
        }
        let mut logical = first.to_string();
        let mut raw = first.to_string();
        while i < physical.len() && physical[i].starts_with([' ', '\t']) {
            logical.push_str(&physical[i][1..]);
            raw.push_str("\r\n");
            raw.push_str(physical[i]);
            i += 1;
        }
        let mut prop = parse_line(&logical).ok_or_else(|| ParseError(format!("unreadable line: {}", clip(&logical))))?;
        prop.raw = Some(raw);
        props.push(prop);
    }
    Ok(props)
}

fn clip(s: &str) -> String {
    s.chars().take(60).collect()
}

fn is_quoted_printable(line: &str) -> bool {
    let head = line.split(':').next().unwrap_or("");
    head.to_ascii_uppercase().contains("QUOTED-PRINTABLE")
}

fn parse_line(line: &str) -> Option<Prop> {
    // The first `:` outside quotes ends the name and parameters.
    let mut in_quotes = false;
    let mut colon = None;
    for (i, c) in line.char_indices() {
        match c {
            '"' => in_quotes = !in_quotes,
            ':' if !in_quotes => {
                colon = Some(i);
                break;
            }
            _ => {}
        }
    }
    let colon = colon?;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let mut pieces = split_unquoted(head, ';').into_iter();
    let full_name = pieces.next()?.trim();
    let (group, name) = match full_name.rsplit_once('.') {
        Some((g, n)) => (Some(g.to_string()), n),
        None => (None, full_name),
    };
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let mut params = Vec::new();
    for piece in pieces {
        if piece.is_empty() {
            continue;
        }
        match piece.split_once('=') {
            Some((n, v)) => params.push(Param {
                name: n.trim().to_ascii_uppercase(),
                values: split_unquoted(v, ',')
                    .into_iter()
                    .map(|v| decode_param(v.trim_matches('"')))
                    .collect(),
            }),
            // vCard 2.1 writes types bare: `TEL;CELL;VOICE`.
            None => params.push(Param {
                name: "TYPE".into(),
                values: vec![piece.trim().to_string()],
            }),
        }
    }
    Some(Prop {
        group,
        name: name.to_ascii_uppercase(),
        params,
        value: value.to_string(),
        raw: None,
    })
}

fn split_unquoted(s: &str, sep: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut in_quotes = false;
    for (i, c) in s.char_indices() {
        if c == '"' {
            in_quotes = !in_quotes;
        } else if c == sep && !in_quotes {
            parts.push(&s[start..i]);
            start = i + c.len_utf8();
        }
    }
    parts.push(&s[start..]);
    parts
}

/// Brings a vCard 2.1 card (old phone exports) up to 3.0 so the rest of the
/// code deals with one escaping scheme. Used by import only: it rewrites the
/// card, which is fine for a file the user chose to convert.
pub fn upgrade_from_21(card: &mut VCard) {
    if !card.version().starts_with("2.") {
        return;
    }
    for p in &mut card.props {
        let qp = p
            .param("ENCODING")
            .is_some_and(|e| e.values.iter().any(|v| v.eq_ignore_ascii_case("QUOTED-PRINTABLE")));
        if qp {
            let decoded = decode_qp(&p.value);
            // Structured values keep their `;` separators; newlines and
            // commas become escapes, as 3.0 expects.
            p.value = decoded.replace("\r\n", "\\n").replace('\n', "\\n");
        }
        if !matches!(p.name.as_str(), "N" | "ADR" | "ORG" | "PHOTO" | "LOGO" | "SOUND" | "KEY" | "CATEGORIES")
            && !p.value.contains("\\,")
        {
            p.value = p.value.replace(',', "\\,");
        }
        p.params.retain(|x| {
            !(x.name == "CHARSET"
                || (x.name == "ENCODING"
                    && x.values.iter().any(|v| v.eq_ignore_ascii_case("QUOTED-PRINTABLE"))))
        });
        for x in &mut p.params {
            if x.name == "ENCODING" && x.values.iter().any(|v| v.eq_ignore_ascii_case("BASE64")) {
                x.values = vec!["b".into()];
            }
        }
        p.raw = None;
    }
    card.set_single("VERSION", Some("3.0".into()));
}

/// Rewrites a vCard 4.0 card as 3.0, the version every sync client reads
/// (Apple's read nothing newer). Only what the two versions write
/// differently is touched; every other line keeps its bytes. Returns false,
/// and changes nothing, for a card that is not 4.0.
pub fn downgrade_to_30(card: &mut VCard) -> bool {
    if !card.is_v4() {
        return false;
    }
    for p in &mut card.props {
        let before = (p.name.clone(), p.params.clone(), p.value.clone());
        // PREF=1 becomes TYPE=pref.
        if p.params.iter().any(|x| x.name == "PREF") {
            p.params.retain(|x| x.name != "PREF");
            if !p.types().iter().any(|t| t == "pref") {
                p.params.push(Param { name: "TYPE".into(), values: vec!["pref".into()] });
            }
        }
        match p.name.as_str() {
            "KIND" => p.name = "X-ADDRESSBOOKSERVER-KIND".into(),
            "MEMBER" => p.name = "X-ADDRESSBOOKSERVER-MEMBER".into(),
            // Embedded data moves from a `data:` address to ENCODING=b.
            "PHOTO" | "LOGO" | "SOUND" | "KEY" => {
                let value = p.value.trim().to_string();
                let embedded = (value.len() > 5 && value[..5].eq_ignore_ascii_case("data:"))
                    .then(|| value[5..].split_once(','))
                    .flatten()
                    .filter(|(meta, _)| meta.to_ascii_lowercase().ends_with(";base64"));
                if let Some((meta, data)) = embedded {
                    let mime = meta.split(';').next().unwrap_or("");
                    let kind = mime.rsplit('/').next().unwrap_or("").to_ascii_uppercase();
                    p.params.retain(|x| !matches!(x.name.as_str(), "VALUE" | "MEDIATYPE" | "ENCODING" | "TYPE"));
                    p.params.push(Param { name: "ENCODING".into(), values: vec!["b".into()] });
                    if !kind.is_empty() {
                        p.params.push(Param { name: "TYPE".into(), values: vec![kind] });
                    }
                    p.value = data.to_string();
                } else if value.contains("://") && p.param("VALUE").is_none() {
                    p.params.retain(|x| x.name != "MEDIATYPE");
                    p.params.push(Param { name: "VALUE".into(), values: vec!["uri".into()] });
                }
            }
            // Dates: 3.0 writes dashes, has no year-less form (the year 1604
            // marks one, as phones expect) and no ANNIVERSARY of its own.
            "BDAY" | "ANNIVERSARY" => {
                let text = p.param("VALUE").is_some_and(|v| v.values.iter().any(|x| x.eq_ignore_ascii_case("text")));
                let v = p.value.trim().to_string();
                let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
                if !text {
                    if let Some(md) = v.strip_prefix("--").map(|r| r.replace('-', "")).filter(|r| r.len() == 4 && digits(r)) {
                        p.params.retain(|x| x.name != "VALUE" && x.name != "X-APPLE-OMIT-YEAR");
                        p.params.push(Param { name: "X-APPLE-OMIT-YEAR".into(), values: vec!["1604".into()] });
                        p.value = format!("1604-{}-{}", &md[..2], &md[2..]);
                    } else if v.len() == 8 && digits(&v) {
                        p.params.retain(|x| x.name != "VALUE");
                        p.value = format!("{}-{}-{}", &v[..4], &v[4..6], &v[6..]);
                    }
                }
                if p.name == "ANNIVERSARY" {
                    p.name = "X-ANNIVERSARY".into();
                }
            }
            "TEL" => {
                if p.value.len() > 4 && p.value[..4].eq_ignore_ascii_case("tel:") {
                    p.value = p.value[4..].to_string();
                }
                p.params.retain(|x| !(x.name == "VALUE" && x.values.iter().any(|v| v.eq_ignore_ascii_case("uri"))));
            }
            "VERSION" => p.value = "3.0".into(),
            _ => {}
        }
        if before != (p.name.clone(), p.params.clone(), p.value.clone()) {
            p.raw = None;
        }
    }
    true
}

/// Characters that show nothing and mean nothing in a contact: control
/// codes left by old software or a bad copy-and-paste, stray byte-order
/// marks and zero-width spaces. Tabs and line breaks are not junk, and
/// neither are the joiners that emoji and some scripts are built with.
pub fn is_junk(c: char) -> bool {
    match c {
        '\t' | '\n' | '\r' => false,
        '\u{200B}' | '\u{FEFF}' | '\u{FFFE}' | '\u{FFFF}' => true,
        c => c.is_control(),
    }
}

/// Takes junk characters out of every value and parameter. Lines without
/// any keep their bytes. Returns how many properties were cleaned.
pub fn strip_junk(card: &mut VCard) -> usize {
    let mut cleaned = 0;
    for p in &mut card.props {
        let dirty = p.value.contains(is_junk) || p.params.iter().any(|x| x.values.iter().any(|v| v.contains(is_junk)));
        if !dirty {
            continue;
        }
        p.value.retain(|c| !is_junk(c));
        for x in &mut p.params {
            for v in &mut x.values {
                v.retain(|c| !is_junk(c));
            }
        }
        p.raw = None;
        cleaned += 1;
    }
    cleaned
}

fn decode_qp(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'='
            && i + 2 < bytes.len()
            && let Some(b) = std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A short hex digest of the card text, used as its `ETag`.
pub fn etag(text: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(text.as_bytes());
    let mut s = String::with_capacity(32);
    for b in &digest[..16] {
        let _ = write!(s, "{b:02x}");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOGLE: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ada Lovelace\r\nN:Lovelace;Ada;;;\r\nitem1.EMAIL;TYPE=INTERNET:ada@example.com\r\nitem1.X-ABLabel:Custom\r\nTEL;TYPE=CELL:+1 555 0100\r\nX-UNKNOWN;FOO=\"a;b\":keep, me\\, exactly\r\nNOTE:A very long note that goes on and on and on and on and on and on and \r\n on, folded by the sender in its own way.\r\nCATEGORIES:myContacts,Friends\r\nEND:VCARD\r\n";

    #[test]
    fn untouched_card_round_trips_byte_for_byte() {
        let card = parse_one(GOOGLE).unwrap();
        assert_eq!(card.to_text(), GOOGLE);
    }

    #[test]
    fn editing_one_property_leaves_the_others_alone() {
        let mut card = parse_one(GOOGLE).unwrap();
        card.set_single("FN", Some("Ada King".into()));
        let text = card.to_text();
        assert!(text.contains("FN:Ada King\r\n"));
        assert!(text.contains("X-UNKNOWN;FOO=\"a;b\":keep, me\\, exactly\r\n"));
        assert!(text.contains("and on and \r\n on, folded by the sender"));
    }

    #[test]
    fn folds_long_lines_on_character_boundaries() {
        let mut card = VCard::new("4.0");
        card.props.push(Prop::new("NOTE", "é".repeat(100)));
        let text = card.to_text();
        for line in text.split("\r\n") {
            assert!(line.len() <= 75, "{}", line.len());
        }
        let back = parse_one(&text).unwrap();
        assert_eq!(back.text("NOTE"), "é".repeat(100));
    }

    #[test]
    fn splits_and_escapes() {
        assert_eq!(split("a\\;b;c\\nd;", ';'), vec!["a;b", "c\nd", ""]);
        assert_eq!(join(&["a;b".into(), "c,d".into()], ';'), "a\\;b;c\\,d");
        assert_eq!(unescape(&escape("x, y; z\\ \n")), "x, y; z\\ \n");
    }

    #[test]
    fn reads_parameters() {
        let card = parse_one("BEGIN:VCARD\nVERSION:2.1\nTEL;CELL;VOICE:123\nADR;TYPE=\"home,work\";LABEL=\"1 Main St:Apt\":;;x\nEND:VCARD\n").unwrap();
        assert_eq!(card.props[1].types(), vec!["cell", "voice"]);
        assert_eq!(card.props[2].types(), vec!["home", "work"]);
        assert_eq!(card.props[2].value, ";;x");
    }

    #[test]
    fn upgrades_quoted_printable() {
        let mut card = parse_one("BEGIN:VCARD\r\nVERSION:2.1\r\nN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:M=C3=BCller;J=C3=\r\n=B6rg\r\nEND:VCARD\r\n").unwrap();
        upgrade_from_21(&mut card);
        assert_eq!(card.value("N"), Some("Müller;Jörg"));
        assert_eq!(card.version(), "3.0");
    }

    #[test]
    fn downgrades_4_0_to_3_0_touching_only_what_differs() {
        let text = "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:u1\r\nFN:Ada Lovelace\r\nN:Lovelace;Ada;;;\r\n\
            TEL;TYPE=cell;PREF=1:+1 555 0100\r\nTEL;VALUE=uri;TYPE=home:tel:+1-555-0101\r\nEMAIL;TYPE=work:ada@example.com\r\n\
            BDAY:18151210\r\nANNIVERSARY:--0704\r\nPHOTO:data:image/jpeg;base64,/9j/4AAQ\r\nKIND:individual\r\n\
            X-CUSTOM;FOO=bar:left alone\r\nNOTE:a\\, b\r\nEND:VCARD\r\n";
        let mut card = parse_one(text).unwrap();
        assert!(downgrade_to_30(&mut card));
        let out = card.to_text();
        for line in [
            "VERSION:3.0", "TEL;TYPE=cell;TYPE=pref:+1 555 0100", "TEL;TYPE=home:+1-555-0101", "EMAIL;TYPE=work:ada@example.com",
            "BDAY:1815-12-10", "X-ANNIVERSARY;X-APPLE-OMIT-YEAR=1604:1604-07-04", "PHOTO;ENCODING=b;TYPE=JPEG:/9j/4AAQ",
            "X-ADDRESSBOOKSERVER-KIND:individual", "X-CUSTOM;FOO=bar:left alone", "NOTE:a\\, b", "UID:u1",
        ] {
            assert!(out.contains(&format!("\r\n{line}\r\n")), "missing {line} in\n{out}");
        }
        // A 3.0 card is left exactly as it is.
        let mut old = parse_one(&out).unwrap();
        assert!(!downgrade_to_30(&mut old));
        assert_eq!(old.to_text(), out);
    }

    #[test]
    fn strips_junk_and_nothing_else() {
        let text = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Ada\u{7} Love\u{200B}lace\r\nNOTE:Tab\there\\nfamily \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\r\n\
            TEL;TYPE=\"ce\u{1}ll\":+1 555 0100\u{FEFF}\r\nX-KEEP;A=b:untouched  line\r\nEND:VCARD\r\n";
        let mut card = parse_one(text).unwrap();
        assert_eq!(strip_junk(&mut card), 2);
        let out = card.to_text();
        assert!(out.contains("\r\nFN:Ada Lovelace\r\n") && out.contains("\r\nTEL;TYPE=cell:+1 555 0100\r\n"), "{out}");
        // The emoji's joiners and the tab stay, and so does every clean line.
        assert!(out.contains("NOTE:Tab\there\\nfamily \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\r\n") && out.contains("X-KEEP;A=b:untouched  line\r\n"));
        assert_eq!(strip_junk(&mut card), 0);
    }

    #[test]
    fn rejects_broken_files() {
        assert!(parse_one("BEGIN:VCARD\nVERSION:3.0\nFN:x\n").is_err());
        assert!(parse_one("hello").is_err());
        assert_eq!(parse_all(&format!("{GOOGLE}{GOOGLE}")).unwrap().len(), 2);
    }

    #[test]
    fn finds_group_members() {
        let card = parse_one("BEGIN:VCARD\nVERSION:3.0\nFN:Team\nX-ADDRESSBOOKSERVER-KIND:group\nX-ADDRESSBOOKSERVER-MEMBER:urn:uuid:abc\nEND:VCARD\n").unwrap();
        assert!(card.is_group());
        assert_eq!(card.members(), vec!["abc"]);
    }
}
