//! The web UI's picture of a contact (`View`) and how it maps onto a vCard.
//!
//! `view` reads a card into fields the editor understands. `apply` writes an
//! edited view back **into the same card**: it changes only the properties
//! whose fields differ and leaves everything else (unknown properties,
//! parameters, the sender's formatting) untouched.

use std::collections::{HashMap, HashSet};

use base64::Engine as _;
use serde::{Deserialize, Serialize};

use crate::vcard::{self, Prop, VCard, escape, unescape};

/// The category that marks a starred contact (Google's export uses it too).
pub const STARRED: &str = "starred";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Item {
    /// Index of the property this came from; absent for a new entry.
    pub r#ref: Option<usize>,
    /// `home`, `work`, `mobile`, …, or `custom` (then `label` holds the text).
    pub r#type: String,
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Address {
    pub r#ref: Option<usize>,
    pub r#type: String,
    pub label: String,
    pub pobox: String,
    pub ext: String,
    pub street: String,
    pub city: String,
    pub region: String,
    pub postcode: String,
    pub country: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct View {
    pub prefix: String,
    pub given: String,
    pub middle: String,
    pub family: String,
    pub suffix: String,
    pub full_name: String,
    pub nickname: String,
    pub phonetic_given: String,
    pub phonetic_family: String,
    pub company: String,
    pub department: String,
    pub title: String,
    pub emails: Vec<Item>,
    pub phones: Vec<Item>,
    pub addresses: Vec<Address>,
    pub urls: Vec<Item>,
    pub ims: Vec<Item>,
    pub dates: Vec<Item>,
    pub related: Vec<Item>,
    pub custom: Vec<Item>,
    pub notes: String,
    pub labels: Vec<String>,
    pub starred: bool,
    /// Read-only: properties Davit keeps but has no field for.
    #[serde(skip_deserializing)]
    pub other: Vec<(String, String)>,
    #[serde(skip_deserializing)]
    pub has_photo: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum List {
    Email,
    Phone,
    Address,
    Url,
    Im,
    Date,
    Related,
    Custom,
}

/// The property for user-defined fields; its name comes from `X-ABLabel`.
const CUSTOM_PROP: &str = "X-DAVIT-FIELD";

fn list_of(name: &str) -> Option<List> {
    Some(match name {
        "EMAIL" => List::Email,
        "TEL" => List::Phone,
        "ADR" => List::Address,
        "URL" => List::Url,
        "IMPP" => List::Im,
        "BDAY" | "ANNIVERSARY" | "X-ANNIVERSARY" | "X-ABDATE" => List::Date,
        "RELATED" | "X-ABRELATEDNAMES" => List::Related,
        CUSTOM_PROP => List::Custom,
        _ => return None,
    })
}

/// Properties whose type is carried by an `X-ABLabel`, never by `TYPE`.
fn label_only(name: &str) -> bool {
    matches!(name, "X-ABDATE" | "X-ABRELATEDNAMES" | CUSTOM_PROP)
}

const NOISE: [&str; 3] = ["internet", "pref", "voice"];

/// Apple wraps its built-in labels: `_$!<Home>!$_`.
fn builtin_label(label: &str) -> Option<&str> {
    label.strip_prefix("_$!<")?.strip_suffix(">!$_")
}

fn item_type(card: &VCard, idx: usize) -> (String, String) {
    let prop = &card.props[idx];
    match prop.name.as_str() {
        "BDAY" => return ("birthday".into(), String::new()),
        "ANNIVERSARY" | "X-ANNIVERSARY" => return ("anniversary".into(), String::new()),
        "IMPP" => {
            let v = unescape(&prop.value);
            let scheme = v.split_once(':').map_or("", |(s, _)| s);
            return (scheme.to_ascii_lowercase(), String::new());
        }
        _ => {}
    }
    if let Some((_, label)) = card.label_of(idx) {
        return match builtin_label(&label) {
            Some(inner) => (inner.to_lowercase(), String::new()),
            None if prop.name == CUSTOM_PROP => (String::new(), label),
            None => ("custom".into(), label),
        };
    }
    let types: Vec<String> = prop.types().into_iter().filter(|t| !NOISE.contains(&t.as_str())).collect();
    let has = |t: &str| types.iter().any(|x| x == t);
    let key = if prop.name == "TEL" {
        if has("cell") || has("mobile") {
            "mobile"
        } else if has("fax") && has("work") {
            "work fax"
        } else if has("fax") && has("home") {
            "home fax"
        } else if has("fax") {
            "fax"
        } else if has("pager") {
            "pager"
        } else if has("main") {
            "main"
        } else {
            types.first().map_or("", String::as_str)
        }
    } else {
        types.first().map_or("", String::as_str)
    };
    (key.to_string(), String::new())
}

fn set_item_type(card: &mut VCard, idx: usize, kind: &str, label: &str, dead: &mut HashSet<usize>) {
    let (cur_kind, cur_label) = item_type(card, idx);
    if cur_kind == kind && cur_label == label {
        return;
    }
    let name = card.props[idx].name.clone();
    if matches!(name.as_str(), "BDAY" | "ANNIVERSARY" | "X-ANNIVERSARY" | "IMPP") {
        return;
    }
    let wants_label = label_only(&name) || (kind == "custom" && !label.is_empty());
    let existing = card.label_of(idx).map(|(i, _)| i);
    if wants_label {
        let text = if kind == "custom" || name == CUSTOM_PROP {
            label.to_string()
        } else {
            format!("_$!<{}>!$_", capitalize(kind))
        };
        if let Some(i) = existing {
            card.props[i].set_value(escape(&text));
        } else {
            let group = if let Some(g) = card.props[idx].group.clone() { g } else {
                let g = card.free_group();
                card.props[idx].group = Some(g.clone());
                card.props[idx].touch();
                g
            };
            card.props.push(Prop::new("X-ABLABEL", escape(&text)).with_group(Some(group)));
        }
        if !label_only(&name) {
            let keep: Vec<String> = kept_types(&card.props[idx]);
            card.props[idx].set_types(&keep);
        }
        return;
    }
    if let Some(i) = existing {
        dead.insert(i);
    }
    let mut types = kept_types(&card.props[idx]);
    let mapped: &[&str] = match (name.as_str(), kind) {
        (_, "") => &[],
        ("TEL", "mobile") => &["cell"],
        ("TEL", "work fax") => &["work", "fax"],
        ("TEL", "home fax") => &["home", "fax"],
        _ => &[kind],
    };
    let upper = !card.is_v4();
    for m in mapped {
        types.push(if upper { m.to_ascii_uppercase() } else { (*m).to_string() });
    }
    card.props[idx].set_types(&types);
}

/// The `TYPE` values that say nothing about home/work (`INTERNET`, `PREF`).
fn kept_types(prop: &Prop) -> Vec<String> {
    prop.params
        .iter()
        .filter(|p| p.name == "TYPE")
        .flat_map(|p| p.values.iter())
        .flat_map(|v| v.split(','))
        .filter(|v| NOISE.contains(&v.trim().to_ascii_lowercase().as_str()))
        .map(|v| v.trim().to_string())
        .collect()
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// `YYYY-MM-DD`, or `--MM-DD` when the year is unknown. `None` when the text
/// is not a date we can read (it is then shown and kept as written).
fn read_date(prop: &Prop) -> Option<String> {
    let raw = unescape(&prop.value);
    let raw = raw.trim().split('T').next().unwrap_or("");
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    let (y, m, d) = if let Some(rest) = raw.strip_prefix("--") {
        let rest = rest.replace('-', "");
        if rest.len() != 4 || !digits(&rest) {
            return None;
        }
        (None, rest[..2].to_string(), rest[2..].to_string())
    } else {
        let compact = raw.replace('-', "");
        if compact.len() != 8 || !digits(&compact) {
            return None;
        }
        (Some(compact[..4].to_string()), compact[4..6].to_string(), compact[6..].to_string())
    };
    let omit = prop.param("X-APPLE-OMIT-YEAR").and_then(|p| p.values.first().cloned());
    match y {
        Some(y) if omit.as_deref() != Some(y.as_str()) => Some(format!("{y}-{m}-{d}")),
        _ => Some(format!("--{m}-{d}")),
    }
}

fn write_date(prop: &mut Prop, value: &str, v4: bool) {
    prop.params.retain(|p| p.name != "X-APPLE-OMIT-YEAR" && p.name != "VALUE");
    let value = value.trim();
    let text = if let Some(md) = value.strip_prefix("--") {
        if v4 {
            format!("--{}", md.replace('-', ""))
        } else {
            // vCard 3.0 has no year-less date; this is the form phones read.
            prop.params.push(vcard::Param {
                name: "X-APPLE-OMIT-YEAR".into(),
                values: vec!["1604".into()],
            });
            format!("1604-{md}")
        }
    } else if v4 && value.len() == 10 {
        value.replace('-', "")
    } else {
        value.to_string()
    };
    prop.value = text;
    prop.touch();
}

fn item_value(prop: &Prop) -> String {
    match prop.name.as_str() {
        "BDAY" | "ANNIVERSARY" | "X-ANNIVERSARY" | "X-ABDATE" => {
            read_date(prop).unwrap_or_else(|| unescape(&prop.value))
        }
        "IMPP" => {
            let v = unescape(&prop.value);
            v.split_once(':').map_or(v.clone(), |(_, rest)| rest.to_string())
        }
        "TEL" => {
            let v = unescape(&prop.value);
            let lower = v.to_ascii_lowercase();
            if lower.starts_with("tel:") { v[4..].to_string() } else { v }
        }
        _ => unescape(&prop.value),
    }
}

fn set_item_value(card: &mut VCard, idx: usize, item: &Item) {
    let v4 = card.is_v4();
    let prop = &mut card.props[idx];
    let scheme_changed = prop.name == "IMPP" && item_type_scheme(prop) != item.r#type;
    if item_value(prop) == item.value && !scheme_changed {
        return;
    }
    match prop.name.as_str() {
        "BDAY" | "ANNIVERSARY" | "X-ANNIVERSARY" | "X-ABDATE" => write_date(prop, &item.value, v4),
        "IMPP" => {
            let scheme = if item.r#type.is_empty() { "x-other" } else { item.r#type.as_str() };
            prop.set_value(format!("{scheme}:{}", item.value.trim()));
        }
        "TEL" => {
            prop.params.retain(|p| !(p.name == "VALUE" && p.values.iter().any(|v| v.eq_ignore_ascii_case("uri"))));
            prop.value = item.value.trim().to_string();
            prop.touch();
        }
        "EMAIL" | "URL" => prop.set_value(item.value.trim()),
        _ => prop.set_value(escape(item.value.trim())),
    }
}

fn item_type_scheme(prop: &Prop) -> String {
    let v = unescape(&prop.value);
    v.split_once(':').map_or(String::new(), |(s, _)| s.to_ascii_lowercase())
}

fn padded(value: &str, n: usize) -> Vec<String> {
    let mut parts = vcard::split(value, ';');
    while parts.len() < n {
        parts.push(String::new());
    }
    parts
}

fn categories(card: &VCard) -> Vec<String> {
    let mut seen = HashSet::new();
    card.all("CATEGORIES")
        .flat_map(|p| vcard::split(&p.value, ','))
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty() && seen.insert(c.to_lowercase()))
        .collect()
}

pub fn view(card: &VCard) -> View {
    let mut v = View::default();
    if let Some(n) = card.value("N") {
        let p = padded(n, 5);
        v.family.clone_from(&p[0]);
        v.given.clone_from(&p[1]);
        v.middle.clone_from(&p[2]);
        v.prefix.clone_from(&p[3]);
        v.suffix.clone_from(&p[4]);
    }
    v.full_name = card.text("FN");
    v.nickname = card.text("NICKNAME");
    v.phonetic_given = card.text("X-PHONETIC-FIRST-NAME");
    v.phonetic_family = card.text("X-PHONETIC-LAST-NAME");
    if let Some(org) = card.value("ORG") {
        let p = padded(org, 2);
        v.company.clone_from(&p[0]);
        v.department.clone_from(&p[1]);
    }
    v.title = card.text("TITLE");
    v.notes = card.text("NOTE");
    for c in categories(card) {
        if c.eq_ignore_ascii_case(STARRED) {
            v.starred = true;
        } else {
            v.labels.push(c);
        }
    }
    v.has_photo = photo(card).is_some();
    for (idx, prop) in card.props.iter().enumerate() {
        let Some(list) = list_of(&prop.name) else {
            if !is_known_single(&prop.name) {
                let shown: String = unescape(&prop.value).chars().take(200).collect();
                v.other.push((prop.name.clone(), shown));
            }
            continue;
        };
        let (kind, label) = item_type(card, idx);
        if list == List::Address {
            let p = padded(&prop.value, 7);
            v.addresses.push(Address {
                r#ref: Some(idx),
                r#type: kind,
                label,
                pobox: p[0].clone(),
                ext: p[1].clone(),
                street: p[2].clone(),
                city: p[3].clone(),
                region: p[4].clone(),
                postcode: p[5].clone(),
                country: p[6].clone(),
            });
            continue;
        }
        let item = Item {
            r#ref: Some(idx),
            r#type: kind,
            label,
            value: item_value(prop),
        };
        match list {
            List::Email => v.emails.push(item),
            List::Phone => v.phones.push(item),
            List::Url => v.urls.push(item),
            List::Im => v.ims.push(item),
            List::Date => v.dates.push(item),
            List::Related => v.related.push(item),
            List::Custom => v.custom.push(item),
            List::Address => unreachable!(),
        }
    }
    v
}

/// Properties with their own field in the editor, or that are bookkeeping.
fn is_known_single(name: &str) -> bool {
    matches!(
        name,
        "VERSION"
            | "UID"
            | "REV"
            | "PRODID"
            | "N"
            | "FN"
            | "NICKNAME"
            | "ORG"
            | "TITLE"
            | "NOTE"
            | "CATEGORIES"
            | "PHOTO"
            | "X-ABLABEL"
            | "X-PHONETIC-FIRST-NAME"
            | "X-PHONETIC-LAST-NAME"
            | "KIND"
            | "X-ADDRESSBOOKSERVER-KIND"
            | "MEMBER"
            | "X-ADDRESSBOOKSERVER-MEMBER"
    )
}

/// The name shown for a card built from its parts.
pub fn compose_name(v: &View) -> String {
    let mut s = [&v.prefix, &v.given, &v.middle, &v.family]
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if !v.suffix.trim().is_empty() {
        if !s.is_empty() {
            s.push_str(", ");
        }
        s.push_str(v.suffix.trim());
    }
    s
}

fn opt(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| escape(t))
}

/// Writes an edited view into `card`. Refs in the view are property indexes
/// from `view(card)` on the same card text, so the caller must have checked
/// the `ETag` first.
pub fn apply(card: &mut VCard, new: &View) -> Result<(), String> {
    let old = view(card);
    let v4 = card.is_v4();
    let mut dead: HashSet<usize> = HashSet::new();
    let original_len = card.props.len();
    let managed: HashMap<usize, List> = card
        .props
        .iter()
        .enumerate()
        .filter_map(|(i, p)| list_of(&p.name).map(|l| (i, l)))
        .collect();
    let mut seen: HashSet<usize> = HashSet::new();

    let mut items = |card: &mut VCard, list: List, items: &[Item]| -> Result<(), String> {
        for item in items {
            if item.value.trim().is_empty() {
                continue;
            }
            let idx = if let Some(idx) = item.r#ref {
                if managed.get(&idx) != Some(&list) || !seen.insert(idx) {
                    return Err("the contact changed while it was being edited".into());
                }
                idx
            } else {
                let name = match (list, item.r#type.as_str()) {
                    (List::Email, _) => "EMAIL",
                    (List::Phone, _) => "TEL",
                    (List::Url, _) => "URL",
                    (List::Im, _) => "IMPP",
                    (List::Date, "birthday") if card.get("BDAY").is_none() => "BDAY",
                    (List::Date, "anniversary") if v4 && card.get("ANNIVERSARY").is_none() => "ANNIVERSARY",
                    (List::Date, _) => "X-ABDATE",
                    (List::Related, "custom" | _) if !v4 => "X-ABRELATEDNAMES",
                    (List::Related, _) => "RELATED",
                    (List::Custom, _) => CUSTOM_PROP,
                    (List::Address, _) => unreachable!(),
                };
                let mut prop = Prop::new(name, "");
                if name == "RELATED" {
                    prop = prop.with_param("VALUE", "text");
                }
                card.props.push(prop);
                card.props.len() - 1
            };
            set_item_value(card, idx, item);
            let mut kind = item.r#type.as_str();
            // A year-less birthday or a second birthday has no standard
            // property, so it is stored as a labelled date.
            if card.props[idx].name == "X-ABDATE" && kind.is_empty() {
                kind = "custom";
            }
            set_item_type(card, idx, kind, item.label.trim(), &mut dead);
        }
        Ok(())
    };
    items(card, List::Email, &new.emails)?;
    items(card, List::Phone, &new.phones)?;
    items(card, List::Url, &new.urls)?;
    items(card, List::Im, &new.ims)?;
    items(card, List::Date, &new.dates)?;
    items(card, List::Related, &new.related)?;
    items(card, List::Custom, &new.custom)?;

    for a in &new.addresses {
        let parts = [&a.pobox, &a.ext, &a.street, &a.city, &a.region, &a.postcode, &a.country];
        if parts.iter().all(|p| p.trim().is_empty()) {
            continue;
        }
        let idx = if let Some(idx) = a.r#ref {
            if managed.get(&idx) != Some(&List::Address) || !seen.insert(idx) {
                return Err("the contact changed while it was being edited".into());
            }
            idx
        } else {
            card.props.push(Prop::new("ADR", ""));
            card.props.len() - 1
        };
        let current = padded(&card.props[idx].value, 7);
        let wanted: Vec<String> = parts.iter().map(|p| p.trim().to_string()).collect();
        if current[..7] != wanted[..] {
            // Components past the seventh (non-standard) are kept.
            let mut all = wanted;
            all.extend(current.into_iter().skip(7));
            card.props[idx].set_value(vcard::join(&all, ';'));
            // A stale formatted label would contradict the new address.
            card.props[idx].params.retain(|p| p.name != "LABEL");
        }
        set_item_type(card, idx, &a.r#type, a.label.trim(), &mut dead);
    }

    // Entries the editor no longer lists were deleted there.
    for &idx in managed.keys() {
        if !seen.contains(&idx) {
            dead.insert(idx);
            if let Some((label_idx, _)) = card.label_of(idx) {
                dead.insert(label_idx);
            }
        }
    }
    debug_assert!(dead.iter().all(|&i| i < original_len));

    let name_changed = (&new.prefix, &new.given, &new.middle, &new.family, &new.suffix)
        != (&old.prefix, &old.given, &old.middle, &old.family, &old.suffix);
    if name_changed || card.get("N").is_none() {
        let mut parts = card.value("N").map_or_else(|| vec![String::new(); 5], |n| padded(n, 5));
        for (slot, val) in [(0, &new.family), (1, &new.given), (2, &new.middle), (3, &new.prefix), (4, &new.suffix)] {
            parts[slot] = val.trim().to_string();
        }
        card.set_single("N", Some(vcard::join(&parts, ';')));
    }
    for (name, old_v, new_v) in [
        ("NICKNAME", &old.nickname, &new.nickname),
        ("TITLE", &old.title, &new.title),
        ("NOTE", &old.notes, &new.notes),
        ("X-PHONETIC-FIRST-NAME", &old.phonetic_given, &new.phonetic_given),
        ("X-PHONETIC-LAST-NAME", &old.phonetic_family, &new.phonetic_family),
    ] {
        if old_v != new_v {
            // Notes keep their inner blank lines; only the ends are trimmed.
            card.set_single(name, opt(new_v));
        }
    }
    if (&old.company, &old.department) != (&new.company, &new.department) {
        let mut parts = card.value("ORG").map(|o| vcard::split(o, ';')).unwrap_or_default();
        while parts.len() < 2 {
            parts.push(String::new());
        }
        parts[0] = new.company.trim().to_string();
        parts[1] = new.department.trim().to_string();
        while parts.last().is_some_and(String::is_empty) {
            parts.pop();
        }
        card.set_single("ORG", (!parts.is_empty()).then(|| vcard::join(&parts, ';')));
    }

    if old.labels != new.labels || old.starred != new.starred {
        set_categories(card, &new.labels, new.starred);
    }

    // The display name follows the name parts unless it was typed by hand.
    // A contact without name parts is called by its company, email or
    // phone; its display name follows that only if it was taken from it,
    // never when an app wrote a display name of its own.
    let composed = compose_name(new);
    let fallback = |v: &View| {
        [v.company.trim(), v.emails.first().map_or("", |e| e.value.trim()), v.phones.first().map_or("", |p| p.value.trim())]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or("")
            .to_string()
    };
    let fn_now = card.text("FN");
    let derived_before = !is_person_named(&old) && fn_now.trim() == fallback(&old);
    if new.full_name.trim() != old.full_name.trim() && !new.full_name.trim().is_empty() {
        card.set_single("FN", Some(escape(new.full_name.trim())));
    } else if name_changed || fn_now.trim().is_empty() || derived_before {
        let name = if composed.is_empty() { fallback(new) } else { composed };
        card.set_single("FN", Some(escape(&name)));
    }

    let mut order: Vec<usize> = dead.into_iter().collect();
    order.sort_unstable_by(|a, b| b.cmp(a));
    for i in order {
        card.props.remove(i);
    }
    Ok(())
}

fn is_person_named(v: &View) -> bool {
    !compose_name(v).is_empty()
}

pub fn set_categories(card: &mut VCard, labels: &[String], starred: bool) {
    let mut seen = HashSet::new();
    let mut all: Vec<String> = labels
        .iter()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case(STARRED) && seen.insert(l.to_lowercase()))
        .collect();
    if starred {
        all.push(STARRED.into());
    }
    let first = card.props.iter().position(|p| p.name == "CATEGORIES");
    let value = vcard::join(&all, ',');
    match first {
        Some(i) => {
            card.props[i].set_value(value);
            let mut n = 0;
            card.props.retain(|p| {
                if p.name == "CATEGORIES" {
                    n += 1;
                    n == 1 && !all.is_empty()
                } else {
                    true
                }
            });
        }
        None if !all.is_empty() => card.props.push(Prop::new("CATEGORIES", value)),
        None => {}
    }
}

/// Adds and removes labels (categories) on a card. Returns whether anything
/// changed.
pub fn change_labels(card: &mut VCard, add: &[String], remove: &[String]) -> bool {
    let v = view(card);
    let mut labels: Vec<String> = v
        .labels
        .iter()
        .filter(|l| !remove.iter().any(|r| r.eq_ignore_ascii_case(l)))
        .cloned()
        .collect();
    for a in add {
        if !labels.iter().any(|l| l.eq_ignore_ascii_case(a)) {
            labels.push(a.clone());
        }
    }
    if labels == v.labels {
        return false;
    }
    set_categories(card, &labels, v.starred);
    true
}

pub fn set_starred(card: &mut VCard, starred: bool) -> bool {
    let v = view(card);
    if v.starred == starred {
        return false;
    }
    set_categories(card, &v.labels, starred);
    true
}

/// A new card for a contact created in the web UI.
pub fn create(new: &View) -> Result<VCard, String> {
    // 3.0: the version every sync client reads.
    let mut card = VCard::new("3.0");
    card.props.push(Prop::new("PRODID", concat!("-//Davit//", env!("CARGO_PKG_VERSION"), "//EN")));
    card.props.push(Prop::new("UID", uuid::Uuid::new_v4().to_string()));
    let mut fresh = new.clone();
    for i in fresh.emails.iter_mut().chain(&mut fresh.phones).chain(&mut fresh.urls).chain(&mut fresh.ims) {
        i.r#ref = None;
    }
    for i in fresh.dates.iter_mut().chain(&mut fresh.related).chain(&mut fresh.custom) {
        i.r#ref = None;
    }
    for a in &mut fresh.addresses {
        a.r#ref = None;
    }
    apply(&mut card, &fresh)?;
    Ok(card)
}

/// Stamps the card with the time of this change.
pub fn touch_rev(card: &mut VCard) {
    let now = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    card.set_single("REV", Some(now));
}

/// The embedded photo as (MIME type, bytes). A photo given as a web link is
/// not fetched: that would let a contact file make the server call out.
pub fn photo(card: &VCard) -> Option<(String, Vec<u8>)> {
    let prop = card.get("PHOTO")?;
    let b64 = base64::engine::general_purpose::STANDARD;
    let lenient = |s: &str| {
        let clean: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        b64.decode(clean.trim_end_matches('=')).or_else(|_| b64.decode(&clean)).ok().or_else(|| {
            base64::engine::general_purpose::STANDARD_NO_PAD.decode(clean.trim_end_matches('=')).ok()
        })
    };
    let value = prop.value.trim();
    if value.len() >= 5 && value[..5].eq_ignore_ascii_case("data:") {
        let (meta, data) = value[5..].split_once(',')?;
        let mime = meta.split(';').next().unwrap_or("image/jpeg").to_ascii_lowercase();
        return Some((mime, lenient(data)?));
    }
    let encoded = prop
        .param("ENCODING")
        .is_some_and(|e| e.values.iter().any(|v| v.eq_ignore_ascii_case("b") || v.eq_ignore_ascii_case("base64")));
    if !encoded {
        return None;
    }
    let kind = prop.types().into_iter().next().unwrap_or_else(|| "jpeg".into());
    let mime = if kind.contains('/') { kind } else { format!("image/{kind}") };
    Some((mime, lenient(value)?))
}

/// The address of a photo the card holds only as an `https` link (as a
/// Google export does), when it has no embedded picture.
pub fn photo_link(card: &VCard) -> Option<String> {
    if photo(card).is_some() {
        return None;
    }
    let value = card.get("PHOTO")?.value.trim();
    (value.len() > 8 && value[..8].eq_ignore_ascii_case("https://") && !value.contains(char::is_whitespace)).then(|| value.to_string())
}

pub fn set_photo(card: &mut VCard, jpeg: &[u8]) {
    let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
    card.remove_all("PHOTO");
    if card.is_v4() {
        card.props.push(Prop::new("PHOTO", format!("data:image/jpeg;base64,{data}")));
    } else {
        card.props.push(Prop::new("PHOTO", data).with_param("ENCODING", "b").with_param("TYPE", "JPEG"));
    }
}

/// What the database stores beside the card text, for lists and search.
#[derive(Debug, Default, Clone)]
pub struct Index {
    pub uid: String,
    pub is_group: bool,
    pub name: String,
    pub sort_given: String,
    pub sort_family: String,
    pub org: String,
    pub title: String,
    pub emails: String,
    pub phones: String,
    pub labels: String,
    pub starred: bool,
    pub has_photo: bool,
    pub search: String,
    /// More fields the list can show as columns, as a JSON object holding
    /// only those that are filled in (see `list_extra`).
    pub extra: String,
}

/// The version of what `list_extra` writes. Raising it makes the server
/// recompute every card's list fields at start (`db::refresh_list_extra`).
pub const LIST_EXTRA_VERSION: i64 = 2;

/// The fields beyond name, email, phone, job and labels that the contact
/// list can show as columns and filter on. Fields with several entries are
/// lists; empty ones are left out.
fn list_extra(v: &View) -> String {
    let trim = |s: &str| s.trim().to_string();
    let values = |items: &[Item]| items.iter().map(|i| trim(&i.value)).filter(|s| !s.is_empty()).collect::<Vec<_>>();
    let parts = |f: fn(&Address) -> &str| v.addresses.iter().map(|a| trim(f(a))).filter(|s| !s.is_empty()).collect::<Vec<_>>();
    let lines = v.addresses.iter().map(|a| {
        [&a.street, &a.ext, &a.pobox, &a.city, &a.region, &a.postcode, &a.country].iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
    });
    let birthday = v.dates.iter().find(|d| d.r#type == "birthday").map_or(String::new(), |d| trim(&d.value));
    let custom = v.custom.iter().filter(|f| !f.value.trim().is_empty()).map(|f| format!("{}: {}", f.label.trim(), f.value.trim()));
    let phonetic = [v.phonetic_given.trim(), v.phonetic_family.trim()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
    let notes: String = v.notes.trim().chars().take(2000).collect();
    let mut m = serde_json::Map::new();
    let mut put = |k: &str, val: serde_json::Value| {
        let empty = match &val {
            serde_json::Value::String(s) => s.is_empty(),
            serde_json::Value::Array(a) => a.is_empty(),
            _ => false,
        };
        if !empty {
            m.insert(k.into(), val);
        }
    };
    for (k, val) in [
        ("prefix", trim(&v.prefix)),
        ("given", trim(&v.given)),
        ("middle", trim(&v.middle)),
        ("family", trim(&v.family)),
        ("suffix", trim(&v.suffix)),
        ("nickname", trim(&v.nickname)),
        ("phonetic", phonetic),
        ("department", trim(&v.department)),
        ("birthday", birthday),
        ("notes", notes),
    ] {
        put(k, val.into());
    }
    for (k, val) in [
        ("address", lines.filter(|l| !l.is_empty()).collect::<Vec<_>>()),
        ("city", parts(|a| &a.city)),
        ("region", parts(|a| &a.region)),
        ("postcode", parts(|a| &a.postcode)),
        ("country", parts(|a| &a.country)),
        ("website", values(&v.urls)),
        ("chat", values(&v.ims)),
        ("related", values(&v.related)),
        ("dates", values(&v.dates)),
        ("custom", custom.collect()),
    ] {
        put(k, val.into());
    }
    serde_json::Value::Object(m).to_string()
}

pub fn index(card: &VCard) -> Index {
    let v = view(card);
    let composed = compose_name(&v);
    let name = [v.full_name.trim(), composed.as_str(), v.company.trim()]
        .into_iter()
        .chain(v.emails.first().map(|e| e.value.trim()))
        .chain(v.phones.first().map(|p| p.value.trim()))
        .find(|s| !s.is_empty())
        .unwrap_or("")
        .to_string();
    let lines = |items: &[Item]| items.iter().map(|i| i.value.trim()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
    let mut search = vec![name.clone(), composed, v.nickname.clone(), v.company.clone(), v.department.clone(), v.title.clone()];
    search.extend(v.emails.iter().map(|i| i.value.clone()));
    for p in &v.phones {
        search.push(p.value.clone());
        search.push(p.value.chars().filter(char::is_ascii_digit).collect());
    }
    for a in &v.addresses {
        search.push([&a.street, &a.city, &a.region, &a.postcode, &a.country].map(String::as_str).join(" "));
    }
    search.extend(v.urls.iter().chain(&v.ims).chain(&v.related).chain(&v.custom).map(|i| i.value.clone()));
    search.push(v.notes.chars().take(400).collect());
    let search = search.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ").to_lowercase();
    // People sort by name; a company-only card sorts by its company.
    let sort_key = |primary: &str, secondary: &str| {
        let k = format!("{} {}", primary.trim(), secondary.trim()).trim().to_lowercase();
        if k.is_empty() { name.to_lowercase() } else { k }
    };
    Index {
        uid: card.uid().unwrap_or_default(),
        is_group: card.is_group(),
        sort_given: sort_key(&v.given, &v.family),
        sort_family: sort_key(&v.family, &v.given),
        org: v.company.trim().to_string(),
        title: v.title.trim().to_string(),
        emails: lines(&v.emails),
        phones: lines(&v.phones),
        labels: v.labels.join("\n"),
        starred: v.starred,
        has_photo: v.has_photo,
        search,
        extra: list_extra(&v),
        name,
    }
}

fn norm_for_compare(name: &str, value: &str) -> String {
    match name {
        "TEL" => value.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect(),
        "EMAIL" => unescape(value).trim().to_lowercase(),
        _ => unescape(value).split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase(),
    }
}

/// Folds `others` into a copy of `primary`. Nothing is dropped: values the
/// primary lacks are added, and where both have a single-valued field the
/// primary wins and the other's value survives in the note.
pub fn merge(primary: &VCard, others: &[VCard]) -> VCard {
    let mut out = primary.clone();
    for other in others {
        let mut groups: HashMap<String, String> = HashMap::new();
        let mut labels = view(&out).labels;
        let mut starred = view(&out).starred;
        let ov = view(other);
        for l in ov.labels {
            if !labels.iter().any(|x| x.eq_ignore_ascii_case(&l)) {
                labels.push(l);
            }
        }
        starred |= ov.starred;
        for p in &other.props {
            match p.name.as_str() {
                "VERSION" | "UID" | "REV" | "PRODID" | "KIND" | "CATEGORIES" | "X-ABLABEL" => continue,
                "PHOTO" => {
                    if photo(&out).is_none()
                        && let Some((_, bytes)) = photo(other)
                    {
                        set_photo(&mut out, &bytes);
                    }
                    continue;
                }
                "NOTE" => {
                    let theirs = unescape(&p.value);
                    let mine = out.text("NOTE");
                    if !theirs.trim().is_empty() && !mine.contains(theirs.trim()) {
                        let joined = if mine.trim().is_empty() { theirs } else { format!("{mine}\n\n{theirs}") };
                        out.set_single("NOTE", Some(escape(&joined)));
                    }
                    continue;
                }
                "N" | "FN" | "ORG" | "TITLE" | "NICKNAME" | "BDAY" | "ANNIVERSARY" | "GENDER" => {
                    let empty = |c: &VCard| c.value(&p.name).is_none_or(|v| v.replace(';', "").trim().is_empty());
                    if empty(&out) {
                        out.remove_all(&p.name);
                        out.props.push(strip_raw(p));
                    }
                    continue;
                }
                _ => {}
            }
            let key = norm_for_compare(&p.name, &p.value);
            if out.props.iter().any(|x| x.name == p.name && norm_for_compare(&x.name, &x.value) == key) {
                continue;
            }
            let mut copy = strip_raw(p);
            if let Some(g) = &p.group {
                let fresh = groups.entry(g.to_ascii_lowercase()).or_insert_with(|| out.free_group()).clone();
                copy.group = Some(fresh.clone());
                out.props.push(copy);
                // The label travels with the property it names.
                let idx = other.props.iter().position(|x| std::ptr::eq(x, p)).unwrap_or(0);
                if let Some((label_idx, _)) = other.label_of(idx) {
                    let already = out.props.iter().any(|x| {
                        x.name == "X-ABLABEL" && x.group.as_deref().is_some_and(|xg| xg.eq_ignore_ascii_case(&fresh))
                    });
                    if !already {
                        let mut label = strip_raw(&other.props[label_idx]);
                        label.group = Some(fresh);
                        out.props.push(label);
                    }
                }
            } else {
                out.props.push(copy);
            }
        }
        set_categories(&mut out, &labels, starred);
    }
    out
}

fn strip_raw(p: &Prop) -> Prop {
    let mut c = p.clone();
    c.touch();
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcard::parse_one;

    const CARD: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nPRODID:-//Other App//EN\r\nUID:abc-123\r\nFN:Ada Lovelace\r\nN:Lovelace;Ada;;;\r\nitem1.EMAIL;TYPE=INTERNET:ada@example.com\r\nitem1.X-ABLabel:Lab\r\nEMAIL;TYPE=INTERNET;TYPE=WORK;X-EXTRA=1:ada@work.example\r\nTEL;TYPE=CELL;TYPE=PREF:+1 555 0100\r\nADR;TYPE=HOME:;;1 Main St;Springfield;IL;62701;USA\r\nBDAY:1815-12-10\r\nX-SOCIALPROFILE;type=twitter:https://example.com/ada\r\nCATEGORIES:Friends,starred\r\nNOTE:Line one\\nLine two\r\nEND:VCARD\r\n";

    #[test]
    fn reads_fields() {
        let v = view(&parse_one(CARD).unwrap());
        assert_eq!((v.given.as_str(), v.family.as_str()), ("Ada", "Lovelace"));
        assert_eq!(v.emails[0].r#type, "custom");
        assert_eq!(v.emails[0].label, "Lab");
        assert_eq!(v.emails[1].r#type, "work");
        assert_eq!(v.phones[0].r#type, "mobile");
        assert_eq!(v.addresses[0].city, "Springfield");
        assert_eq!(v.dates[0].value, "1815-12-10");
        assert_eq!(v.labels, vec!["Friends"]);
        assert!(v.starred);
        assert_eq!(v.notes, "Line one\nLine two");
        assert_eq!(v.other.len(), 1);
    }

    #[test]
    fn saving_an_unchanged_view_changes_nothing() {
        let mut card = parse_one(CARD).unwrap();
        let v = view(&card);
        apply(&mut card, &v).unwrap();
        assert_eq!(card.to_text(), CARD);
    }

    #[test]
    fn an_edit_touches_only_its_own_line() {
        let mut card = parse_one(CARD).unwrap();
        let mut v = view(&card);
        v.phones[0].value = "+1 555 0199".into();
        apply(&mut card, &v).unwrap();
        let expected = CARD.replace("+1 555 0100", "+1 555 0199");
        assert_eq!(card.to_text(), expected);
    }

    #[test]
    fn adds_removes_and_retypes_entries() {
        let mut card = parse_one(CARD).unwrap();
        let mut v = view(&card);
        v.emails.remove(0);
        v.emails[0].r#type = "home".into();
        v.phones.push(Item { r#type: "custom".into(), label: "Boat".into(), value: "555 0111".into(), ..Item::default() });
        v.dates.push(Item { r#type: "anniversary".into(), value: "--06-01".into(), ..Item::default() });
        apply(&mut card, &v).unwrap();
        let text = card.to_text();
        assert!(!text.contains("ada@example.com"), "{text}");
        assert!(!text.contains("X-ABLabel:Lab"), "{text}");
        assert!(text.contains("EMAIL;TYPE=INTERNET,HOME;X-EXTRA=1:ada@work.example"), "{text}");
        assert!(text.contains("X-SOCIALPROFILE;type=twitter:https://example.com/ada"));
        let again = view(&parse_one(&text).unwrap());
        assert_eq!(again.phones[1].label, "Boat");
        assert_eq!(again.dates[1].r#type, "anniversary");
        assert_eq!(again.dates[1].value, "--06-01");
        assert_eq!(again.emails.len(), 1);
    }

    #[test]
    fn name_edit_updates_display_name() {
        let mut card = parse_one(CARD).unwrap();
        let mut v = view(&card);
        v.family = "King".into();
        apply(&mut card, &v).unwrap();
        assert_eq!(card.text("FN"), "Ada King");
        assert_eq!(card.value("N"), Some("King;Ada;;;"));
    }

    #[test]
    fn a_display_name_without_name_parts_survives_an_edit() {
        // Some apps write only FN. Editing another field must keep it.
        let text = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Wes Lane\r\nTEL:+1 555 0100\r\nEND:VCARD\r\n";
        let mut card = parse_one(text).unwrap();
        let mut v = view(&card);
        v.department = "Sales".into();
        apply(&mut card, &v).unwrap();
        assert_eq!(card.text("FN"), "Wes Lane", "{}", card.to_text());
    }

    #[test]
    fn a_display_name_taken_from_the_company_follows_it() {
        let text = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Acme\r\nORG:Acme\r\nEND:VCARD\r\n";
        let mut card = parse_one(text).unwrap();
        let mut v = view(&card);
        v.company = "Acme Ltd".into();
        apply(&mut card, &v).unwrap();
        assert_eq!(card.text("FN"), "Acme Ltd");
    }

    #[test]
    fn creates_a_card() {
        let v = View {
            given: "Grace".into(),
            family: "Hopper".into(),
            company: "Navy".into(),
            emails: vec![Item { r#type: "work".into(), value: "grace@example.com".into(), ..Item::default() }],
            dates: vec![Item { r#type: "birthday".into(), value: "1906-12-09".into(), ..Item::default() }],
            labels: vec!["Pioneers".into()],
            ..View::default()
        };
        let card = create(&v).unwrap();
        let text = card.to_text();
        let back = view(&parse_one(&text).unwrap());
        assert_eq!(back.full_name, "Grace Hopper");
        assert_eq!(back.emails[0].r#type, "work");
        assert_eq!(back.dates[0].value, "1906-12-09");
        assert_eq!(back.labels, vec!["Pioneers"]);
        assert!(card.uid().is_some());
    }

    #[test]
    fn merges_without_losing_values() {
        let a = parse_one(CARD).unwrap();
        let b = parse_one("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:other\r\nFN:A. Lovelace\r\nN:Lovelace;A.;;;\r\nEMAIL:ADA@example.com\r\nitem1.TEL:555 0222\r\nitem1.X-ABLabel:Club\r\nTITLE:Countess\r\nCATEGORIES:Maths\r\nNOTE:Met in London\r\nEND:VCARD\r\n").unwrap();
        let m = view(&merge(&a, &[b]));
        assert_eq!(m.full_name, "Ada Lovelace");
        assert_eq!(m.emails.len(), 2, "same address in another case is not added twice");
        assert_eq!(m.phones.len(), 2);
        assert_eq!(m.phones[1].label, "Club");
        assert_eq!(m.emails[0].label, "Lab", "group names do not collide");
        assert_eq!(m.title, "Countess");
        assert_eq!(m.labels, vec!["Friends", "Maths"]);
        assert!(m.notes.contains("Line two") && m.notes.contains("Met in London"));
    }

    #[test]
    fn photo_link_is_found_only_without_a_picture() {
        let linked = parse_one("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:A\r\nPHOTO:https://example.com/p/abc\r\nEND:VCARD\r\n").unwrap();
        assert_eq!(photo_link(&linked).as_deref(), Some("https://example.com/p/abc"));
        assert!(!index(&linked).has_photo);
        let mut embedded = linked.clone();
        set_photo(&mut embedded, b"\xff\xd8\xff\xe0fake");
        assert_eq!(photo_link(&embedded), None);
        let plain = parse_one("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:A\r\nPHOTO:http://example.com/p\r\nEND:VCARD\r\n").unwrap();
        assert_eq!(photo_link(&plain), None);
    }

    #[test]
    fn photo_round_trip() {
        let mut card = parse_one(CARD).unwrap();
        set_photo(&mut card, b"\xff\xd8\xff\xe0fake");
        let (mime, bytes) = photo(&parse_one(&card.to_text()).unwrap()).unwrap();
        assert_eq!(mime, "image/jpeg");
        assert_eq!(bytes, b"\xff\xd8\xff\xe0fake");
    }

    #[test]
    fn indexes_for_search() {
        let i = index(&parse_one(CARD).unwrap());
        assert_eq!(i.name, "Ada Lovelace");
        assert_eq!(i.sort_family, "lovelace ada");
        assert!(i.search.contains("15550100"));
        assert!(i.starred && i.labels == "Friends");
    }
}
