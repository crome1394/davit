//! Labels (contact groups).
//!
//! Sync clients store groups in one of two ways, and `DAVx5` lets the user
//! pick either: as `CATEGORIES` on each contact, or as separate "group"
//! cards listing their members. Davit reads both, so labels show up
//! whichever way the phone is set. When writing, a label that already has a
//! group card is changed there; any other label is written as a category.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use rusqlite::Connection;

use crate::vcard::{self, Prop, VCard};
use crate::{contact, db};

pub struct Group {
    pub card: db::Card,
    pub parsed: VCard,
    pub name: String,
    pub members: HashSet<String>,
}

pub fn groups(conn: &Connection, book_id: i64) -> Result<Vec<Group>> {
    Ok(db::group_cards(conn, book_id)?
        .into_iter()
        .filter_map(|card| {
            let parsed = vcard::parse_one(&card.vcard).ok()?;
            let name = parsed.text("FN").trim().to_string();
            let members = parsed.members().into_iter().collect();
            (!name.is_empty()).then_some(Group { card, parsed, name, members })
        })
        .collect())
}

/// Group-card labels per contact UID.
pub fn memberships(groups: &[Group]) -> HashMap<&str, Vec<&str>> {
    let mut map: HashMap<&str, Vec<&str>> = HashMap::new();
    for g in groups {
        for uid in &g.members {
            map.entry(uid.as_str()).or_default().push(g.name.as_str());
        }
    }
    map
}

/// Adds the group-card labels to a contact's category labels.
pub fn merged(categories: &[String], from_groups: Option<&Vec<&str>>) -> Vec<String> {
    let mut all = categories.to_vec();
    for g in from_groups.into_iter().flatten() {
        if !all.iter().any(|l| l.eq_ignore_ascii_case(g)) {
            all.push((*g).to_string());
        }
    }
    all
}

fn set_members(g: &mut Group, add: &[&str], remove: &[&str]) -> bool {
    let apple = g.parsed.get("X-ADDRESSBOOKSERVER-KIND").is_some();
    let prop_name = if apple { "X-ADDRESSBOOKSERVER-MEMBER" } else { "MEMBER" };
    let before = g.parsed.props.len();
    g.parsed.props.retain(|p| {
        !((p.name == "MEMBER" || p.name == "X-ADDRESSBOOKSERVER-MEMBER")
            && remove.contains(&vcard::member_uid(&p.value).as_str()))
    });
    let mut changed = g.parsed.props.len() != before;
    for uid in add {
        if !g.members.contains(*uid) {
            g.parsed.props.push(Prop::new(prop_name, format!("urn:uuid:{uid}")));
            changed = true;
        }
    }
    changed
}

/// Adds and removes labels on the given cards.
pub fn apply(conn: &Connection, book_id: i64, cards: &[db::Card], add: &[String], remove: &[String], source: &str) -> Result<()> {
    let mut groups = groups(conn, book_id)?;
    let uids: Vec<&str> = cards.iter().map(|c| c.uid.as_str()).collect();
    let backed = |name: &str, groups: &[Group]| groups.iter().any(|g| g.name.eq_ignore_ascii_case(name));
    let as_category: Vec<String> = add.iter().filter(|a| !backed(a, &groups)).cloned().collect();
    for g in &mut groups {
        let adding = add.iter().any(|a| a.eq_ignore_ascii_case(&g.name));
        let removing = remove.iter().any(|r| r.eq_ignore_ascii_case(&g.name));
        let changed = match (adding, removing) {
            (true, _) => set_members(g, &uids, &[]),
            (false, true) => set_members(g, &[], &uids),
            (false, false) => false,
        };
        if changed {
            contact::touch_rev(&mut g.parsed);
            db::put_card(conn, book_id, &g.card.href, &g.parsed.to_text(), source).map_err(|e| anyhow::anyhow!("{e}"))?;
        }
    }
    for c in cards {
        let mut parsed = vcard::parse_one(&c.vcard).map_err(|e| anyhow::anyhow!(e.0))?;
        if contact::change_labels(&mut parsed, &as_category, remove) {
            contact::touch_rev(&mut parsed);
            db::put_card(conn, book_id, &c.href, &parsed.to_text(), source).map_err(|e| anyhow::anyhow!("{e}"))?;
        }
    }
    for a in add {
        db::remove_label(conn, book_id, a)?;
    }
    Ok(())
}

/// Sets one contact's labels to exactly `wanted`. Group cards are updated
/// here; returns the labels that belong in the contact's own `CATEGORIES`.
pub fn set_for_contact(
    conn: &Connection,
    book_id: i64,
    uid: &str,
    categories_now: &[String],
    wanted: &[String],
    source: &str,
) -> Result<Vec<String>> {
    let mut groups = groups(conn, book_id)?;
    let mut categories = Vec::new();
    for w in wanted {
        let group_backed = groups.iter().any(|g| g.name.eq_ignore_ascii_case(w));
        let in_categories = categories_now.iter().any(|c| c.eq_ignore_ascii_case(w));
        if !group_backed || in_categories {
            categories.push(w.clone());
        }
    }
    for g in &mut groups {
        let want = wanted.iter().any(|w| w.eq_ignore_ascii_case(&g.name));
        let changed = if want { set_members(g, &[uid], &[]) } else { set_members(g, &[], &[uid]) };
        if changed {
            contact::touch_rev(&mut g.parsed);
            db::put_card(conn, book_id, &g.card.href, &g.parsed.to_text(), source).map_err(|e| anyhow::anyhow!("{e}"))?;
        }
    }
    for w in wanted {
        db::remove_label(conn, book_id, w)?;
    }
    Ok(categories)
}

/// Renames a label everywhere it appears.
pub fn rename(conn: &Connection, book_id: i64, from: &str, to: &str, source: &str) -> Result<()> {
    for mut g in groups(conn, book_id)? {
        if g.name.eq_ignore_ascii_case(from) {
            g.parsed.set_single("FN", Some(vcard::escape(to)));
            if g.parsed.get("N").is_some() {
                g.parsed.set_single("N", Some(format!("{};;;;", vcard::escape(to))));
            }
            contact::touch_rev(&mut g.parsed);
            db::put_card(conn, book_id, &g.card.href, &g.parsed.to_text(), source).map_err(|e| anyhow::anyhow!("{e}"))?;
        }
    }
    for c in db::cards(conn, book_id)? {
        if c.is_group {
            continue;
        }
        let mut parsed = vcard::parse_one(&c.vcard).map_err(|e| anyhow::anyhow!(e.0))?;
        let v = contact::view(&parsed);
        if v.labels.iter().any(|l| l.eq_ignore_ascii_case(from)) {
            let mut labels: Vec<String> = Vec::new();
            for l in &v.labels {
                let l = if l.eq_ignore_ascii_case(from) { to.to_string() } else { l.clone() };
                if !labels.iter().any(|x| x.eq_ignore_ascii_case(&l)) {
                    labels.push(l);
                }
            }
            contact::set_categories(&mut parsed, &labels, v.starred);
            contact::touch_rev(&mut parsed);
            db::put_card(conn, book_id, &c.href, &parsed.to_text(), source).map_err(|e| anyhow::anyhow!("{e}"))?;
        }
    }
    let was_empty = db::empty_labels(conn, book_id)?.iter().any(|l| l.eq_ignore_ascii_case(from));
    db::remove_label(conn, book_id, from)?;
    if was_empty {
        db::add_label(conn, book_id, to)?;
    }
    Ok(())
}

/// Removes a label. The contacts stay; only the label goes.
pub fn delete(conn: &Connection, book_id: i64, name: &str, source: &str) -> Result<()> {
    for g in groups(conn, book_id)? {
        if g.name.eq_ignore_ascii_case(name) {
            db::delete_card(conn, book_id, &g.card.href, source)?;
        }
    }
    let cards: Vec<db::Card> = db::cards(conn, book_id)?.into_iter().filter(|c| !c.is_group).collect();
    for c in cards {
        let mut parsed = vcard::parse_one(&c.vcard).map_err(|e| anyhow::anyhow!(e.0))?;
        if contact::change_labels(&mut parsed, &[], &[name.to_string()]) {
            contact::touch_rev(&mut parsed);
            db::put_card(conn, book_id, &c.href, &parsed.to_text(), source).map_err(|e| anyhow::anyhow!("{e}"))?;
        }
    }
    db::remove_label(conn, book_id, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(uid: &str, cats: &str) -> String {
        format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:P {uid}\r\nN:{uid};P;;;\r\n{cats}END:VCARD\r\n")
    }

    fn setup() -> (Connection, i64) {
        let conn = db::open_memory();
        let user = db::create_user(&conn, "ada", "h", false).unwrap();
        let book = db::books(&conn, user).unwrap()[0].id;
        db::put_card(&conn, book, "a.vcf", &person("a", "CATEGORIES:Friends\r\n"), "t").unwrap();
        db::put_card(&conn, book, "b.vcf", &person("b", ""), "t").unwrap();
        let group = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:g\r\nFN:Team\r\nN:Team;;;;\r\nX-ADDRESSBOOKSERVER-KIND:group\r\nX-ADDRESSBOOKSERVER-MEMBER:urn:uuid:b\r\nEND:VCARD\r\n";
        db::put_card(&conn, book, "g.vcf", group, "t").unwrap();
        (conn, book)
    }

    fn labels_of(conn: &Connection, book: i64, uid: &str) -> Vec<String> {
        let groups = groups(conn, book).unwrap();
        let map = memberships(&groups);
        let card = db::card_by_uid(conn, book, uid).unwrap().unwrap();
        let v = contact::view(&vcard::parse_one(&card.vcard).unwrap());
        merged(&v.labels, map.get(uid))
    }

    #[test]
    fn reads_both_kinds() {
        let (conn, book) = setup();
        assert_eq!(labels_of(&conn, book, "a"), vec!["Friends"]);
        assert_eq!(labels_of(&conn, book, "b"), vec!["Team"]);
    }

    #[test]
    fn writes_to_the_group_card_when_there_is_one() {
        let (conn, book) = setup();
        let a = db::card_by_uid(&conn, book, "a").unwrap().unwrap();
        apply(&conn, book, &[a], &["team".into(), "New".into()], &["Friends".into()], "t").unwrap();
        assert_eq!(labels_of(&conn, book, "a"), vec!["New", "Team"]);
        let g = db::card_by_uid(&conn, book, "g").unwrap().unwrap();
        assert!(g.vcard.contains("X-ADDRESSBOOKSERVER-MEMBER:urn:uuid:a"));
        let a = db::card_by_uid(&conn, book, "a").unwrap().unwrap();
        assert!(a.vcard.contains("CATEGORIES:New") && !a.vcard.contains("Team"));
    }

    #[test]
    fn sets_renames_and_deletes() {
        let (conn, book) = setup();
        let cats = set_for_contact(&conn, book, "b", &[], &["Friends".into()], "t").unwrap();
        assert_eq!(cats, vec!["Friends"]);
        assert!(!db::card_by_uid(&conn, book, "g").unwrap().unwrap().vcard.contains("urn:uuid:b"));
        rename(&conn, book, "friends", "Pals", "t").unwrap();
        assert_eq!(labels_of(&conn, book, "a"), vec!["Pals"]);
        rename(&conn, book, "Team", "Crew", "t").unwrap();
        assert_eq!(groups(&conn, book).unwrap()[0].name, "Crew");
        delete(&conn, book, "Crew", "t").unwrap();
        assert!(groups(&conn, book).unwrap().is_empty());
        delete(&conn, book, "Pals", "t").unwrap();
        assert_eq!(labels_of(&conn, book, "a"), [] as [std::string::String; 0]);
    }
}
