//! Invitations by email (iTIP, RFC 5546, carried by iMIP, RFC 6047): the
//! calendar text of invitations, updates, cancellations and replies, and
//! applying those that arrive. Pure functions; `mail.rs` moves the mail.

use chrono::{DateTime, Utc};

use crate::event::{self, address};
use crate::ical::{self, Component};
use crate::vcard::{Param, Prop, escape};

fn is_event(c: &Component) -> bool {
    c.name == "VEVENT"
}

fn main_event(object: &Component) -> Option<&Component> {
    object
        .children
        .iter()
        .find(|c| is_event(c) && c.get("RECURRENCE-ID").is_none())
        .or_else(|| object.children.iter().find(|c| is_event(c)))
}

/// The organiser's address, if the event has one.
pub fn organizer(object: &Component) -> Option<String> {
    main_event(object)
        .and_then(|e| e.get("ORGANIZER"))
        .map(address)
}

/// Everyone invited (not the organiser), as (address, name).
pub fn guests(object: &Component) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let org = organizer(object);
    for e in object.children.iter().filter(|c| is_event(c)) {
        for a in e.all("ATTENDEE") {
            let email = address(a);
            if email.is_empty()
                || Some(&email) == org.as_ref()
                || out.iter().any(|(x, _)| *x == email)
            {
                continue;
            }
            let name = a
                .param("CN")
                .and_then(|p| p.values.first())
                .cloned()
                .unwrap_or_default();
            out.push((email, name));
        }
    }
    out
}

/// Makes the account the organiser of an event that has guests, and drops
/// the organiser line again (if it is the account's) when the last guest
/// is gone. Returns whether anything changed.
pub fn organize(object: &mut Component, name: &str, email: &str) -> bool {
    let has_guests = object
        .children
        .iter()
        .filter(|c| is_event(c))
        .any(|e| e.all("ATTENDEE").any(|a| address(a) != email));
    let mut changed = false;
    for e in object.children.iter_mut().filter(|c| is_event(c)) {
        let current = e.get("ORGANIZER").map(address);
        match (has_guests, current) {
            (true, None) => {
                let mut prop = Prop::new("ORGANIZER", format!("mailto:{email}"));
                if !name.trim().is_empty() {
                    prop.params.push(Param {
                        name: "CN".into(),
                        values: vec![name.trim().to_string()],
                    });
                }
                e.props.push(prop);
                changed = true;
            }
            (false, Some(org)) if org == email => {
                e.props.retain(|p| p.name != "ORGANIZER");
                changed = true;
            }
            _ => {}
        }
    }
    changed
}

/// The object as sent: `METHOD` at the top, nothing else changed.
fn with_method(object: &Component, method: &str) -> Component {
    let mut out = object.clone();
    out.props.retain(|p| p.name != "METHOD");
    let at = out
        .props
        .iter()
        .position(|p| p.name == "VERSION")
        .map_or(0, |i| i + 1);
    out.props.insert(at, Prop::new("METHOD", method));
    if out.get("PRODID").is_none() {
        out.props.insert(
            0,
            Prop::new(
                "PRODID",
                concat!("-//Davit//", env!("CARGO_PKG_VERSION"), "//EN"),
            ),
        );
    }
    if out.get("VERSION").is_none() {
        out.props.insert(0, Prop::new("VERSION", "2.0"));
    }
    out
}

/// An invitation, or an update to one.
pub fn request(object: &Component) -> String {
    with_method(object, "REQUEST").to_text()
}

/// A cancellation: of the whole event, or of the occurrence `at` (written
/// the way the series writes its start).
pub fn cancel(object: &Component, at: Option<Prop>) -> String {
    let mut out = with_method(object, "CANCEL");
    let main = main_event(object).cloned().unwrap_or_default();
    let mut ev = Component {
        name: "VEVENT".into(),
        ..Component::default()
    };
    for name in [
        "UID",
        "ORGANIZER",
        "SUMMARY",
        "DTSTART",
        "DTEND",
        "DURATION",
    ] {
        if let Some(p) = main.get(name) {
            ev.props.push(p.clone());
        }
    }
    ev.props.extend(main.all("ATTENDEE").cloned());
    let next = main.text("SEQUENCE").trim().parse::<u32>().unwrap_or(0) + 1;
    ev.props.push(Prop::new("SEQUENCE", next.to_string()));
    ev.props.push(Prop::new(
        "DTSTAMP",
        Utc::now().format("%Y%m%dT%H%M%SZ").to_string(),
    ));
    ev.props.push(Prop::new("STATUS", "CANCELLED"));
    if let Some(rid) = at {
        ev.props.push(rid);
    }
    out.children.retain(|c| c.name == "VTIMEZONE");
    out.children.push(ev);
    out.to_text()
}

/// The answer of the guest with address `me`, for the organiser.
pub fn reply(object: &Component, me: &str) -> Option<String> {
    let main = main_event(object)?;
    let mine = main.all("ATTENDEE").find(|a| address(a) == me)?.clone();
    let mut ev = Component {
        name: "VEVENT".into(),
        ..Component::default()
    };
    for name in [
        "UID",
        "SEQUENCE",
        "ORGANIZER",
        "SUMMARY",
        "DTSTART",
        "DTEND",
        "DURATION",
        "RECURRENCE-ID",
    ] {
        if let Some(p) = main.get(name) {
            ev.props.push(p.clone());
        }
    }
    ev.props.push(Prop::new(
        "DTSTAMP",
        Utc::now().format("%Y%m%dT%H%M%SZ").to_string(),
    ));
    let mut me_line = mine;
    me_line.params.retain(|p| p.name != "RSVP");
    me_line.touch();
    ev.props.push(me_line);
    let mut out = with_method(object, "REPLY");
    out.children.retain(|c| c.name == "VTIMEZONE");
    out.children.push(ev);
    Some(out.to_text())
}

/// What guests would want to hear about if it changed: everything about the
/// event except the guest list itself, time stamps and personal alarms.
pub fn details(object: &Component) -> String {
    let mut out = String::new();
    for e in object.children.iter().filter(|c| is_event(c)) {
        for p in &e.props {
            if matches!(p.name.as_str(), "ATTENDEE" | "ORGANIZER" | "DTSTAMP" | "LAST-MODIFIED" | "SEQUENCE" | "COLOR") {
                continue;
            }
            out.push_str(&p.name);
            for x in &p.params {
                out.push_str(&format!(";{}={}", x.name, x.values.join(",")));
            }
            out.push(':');
            out.push_str(&p.value);
            out.push('\n');
        }
        out.push_str("--\n");
    }
    out
}

/// The subject line and plain text of a message about `object`.
pub fn describe(object: &Component, kind: &str, home: chrono_tz::Tz) -> (String, String) {
    let Some(main) = main_event(object) else {
        return (kind.to_string(), String::new());
    };
    let v = event::view(main, home);
    let title = if v.title.trim().is_empty() {
        "(No title)".to_string()
    } else {
        v.title.trim().to_string()
    };
    let when = when_text(&v);
    let subject = match kind {
        "reply-accepted" => format!("Accepted: {title} @ {when}"),
        "reply-declined" => format!("Declined: {title} @ {when}"),
        "reply-tentative" => format!("Tentatively accepted: {title} @ {when}"),
        "cancel" => format!("Cancelled: {title} @ {when}"),
        "update" => format!("Updated invitation: {title} @ {when}"),
        _ => format!("Invitation: {title} @ {when}"),
    };
    let mut text = format!("{title}\n\nWhen: {when}\n");
    if !v.location.trim().is_empty() {
        text.push_str(&format!("Where: {}\n", v.location.trim()));
    }
    if let Some(org) = main.get("ORGANIZER") {
        let name = org
            .param("CN")
            .and_then(|p| p.values.first())
            .cloned()
            .unwrap_or_default();
        text.push_str(&format!(
            "Organiser: {}\n",
            if name.is_empty() {
                address(org)
            } else {
                format!("{name} <{}>", address(org))
            }
        ));
    }
    let guests = guests(object);
    if !guests.is_empty() {
        text.push_str(&format!(
            "Guests: {}\n",
            guests
                .iter()
                .map(|(e, n)| if n.is_empty() {
                    e.clone()
                } else {
                    format!("{n} <{e}>")
                })
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !v.description.trim().is_empty() {
        text.push_str(&format!("\n{}\n", v.description.trim()));
    }
    text.push_str(match kind {
        k if k.starts_with("reply") => "\nThis answer was sent from Davit.\n",
        "cancel" => "\nThe event was cancelled in Davit.\n",
        _ => "\nAnswer with your calendar's Yes, No or Maybe; the attached invite.ics works in any calendar.\n",
    });
    (subject, text)
}

fn when_text(v: &event::View) -> String {
    if v.all_day {
        let first = chrono::NaiveDate::parse_from_str(&v.start, "%Y-%m-%d").ok();
        let last = chrono::NaiveDate::parse_from_str(&v.end, "%Y-%m-%d").ok();
        return match (first, last) {
            (Some(a), Some(b)) if a != b => format!(
                "{} – {} (all day)",
                a.format("%a %b %-d, %Y"),
                b.format("%a %b %-d, %Y")
            ),
            (Some(a), _) => format!("{} (all day)", a.format("%a %b %-d, %Y")),
            _ => v.start.clone(),
        };
    }
    let a = chrono::NaiveDateTime::parse_from_str(&v.start, "%Y-%m-%dT%H:%M").ok();
    let b = chrono::NaiveDateTime::parse_from_str(&v.end, "%Y-%m-%dT%H:%M").ok();
    match (a, b) {
        (Some(a), Some(b)) if a.date() == b.date() => format!(
            "{} – {} ({})",
            a.format("%a %b %-d, %Y %H:%M"),
            b.format("%H:%M"),
            v.timezone
        ),
        (Some(a), Some(b)) => format!(
            "{} – {} ({})",
            a.format("%a %b %-d, %Y %H:%M"),
            b.format("%a %b %-d, %Y %H:%M"),
            v.timezone
        ),
        _ => v.start.clone(),
    }
}

// ------------------------------------------------------------ arriving

/// A calendar message found in an email.
pub struct Incoming {
    pub method: String,
    pub uid: String,
    /// The calendar as received, `METHOD` taken out, ready to store.
    pub object: Component,
}

pub fn incoming(text: &str) -> Option<Incoming> {
    let mut object = ical::parse(text.trim_start_matches('\u{feff}')).ok()?;
    let method = object.text("METHOD").trim().to_ascii_uppercase();
    object.props.retain(|p| p.name != "METHOD");
    let uid = main_event(&object)?.text("UID").trim().to_string();
    (!uid.is_empty() && !method.is_empty()).then_some(Incoming {
        method,
        uid,
        object,
    })
}

fn sequence(object: &Component) -> u32 {
    main_event(object).map_or(0, |e| e.text("SEQUENCE").trim().parse().unwrap_or(0))
}

/// Records a guest's answer (a `REPLY` from `from`) on the stored event.
/// Only the line of the guest who sent it changes. Returns whether it did.
pub fn apply_reply(stored: &mut Component, reply: &Component, from: &str) -> bool {
    let Some(answer) = reply
        .children
        .iter()
        .filter(|c| is_event(c))
        .flat_map(|e| e.all("ATTENDEE"))
        .find(|a| address(a) == from)
    else {
        return false;
    };
    let Some(partstat) = answer
        .param("PARTSTAT")
        .and_then(|p| p.values.first())
        .cloned()
    else {
        return false;
    };
    let mut changed = false;
    for e in stored.children.iter_mut().filter(|c| is_event(c)) {
        for a in e
            .props
            .iter_mut()
            .filter(|p| p.name == "ATTENDEE" && address(p) == from)
        {
            let now = a.param("PARTSTAT").and_then(|p| p.values.first()).cloned();
            if now.as_deref() != Some(partstat.as_str()) {
                a.params
                    .retain(|p| p.name != "PARTSTAT" && p.name != "RSVP");
                a.params.push(Param {
                    name: "PARTSTAT".into(),
                    values: vec![partstat.to_ascii_uppercase()],
                });
                a.touch();
                changed = true;
            }
        }
    }
    changed
}

/// An invitation that arrived, or an update to one already stored. An
/// older version (lower `SEQUENCE`) than the stored one is ignored; an
/// update to the same version keeps the answer already given.
pub fn apply_request(
    stored: Option<&Component>,
    request: &Component,
    mine: &[String],
) -> Option<Component> {
    let mut fresh = request.clone();
    if let Some(old) = stored {
        if sequence(request) < sequence(old) {
            return None;
        }
        if sequence(request) == sequence(old)
            && let Some(answer) = main_event(old).and_then(|e| event::my_status(e, mine))
        {
            let _ = event::set_my_status(&mut fresh, mine, &answer);
        }
    }
    Some(fresh)
}

/// A cancellation: the whole event, or one occurrence of it, is marked
/// cancelled (not deleted: it stays visible, struck through, until the
/// owner removes it).
pub fn apply_cancel(stored: &mut Component, cancel: &Component, home: chrono_tz::Tz) -> bool {
    let rid: Option<DateTime<Utc>> = cancel
        .children
        .iter()
        .filter(|c| is_event(c))
        .find_map(|e| e.get("RECURRENCE-ID").and_then(ical::when))
        .map(|w| w.utc(home));
    if let Some(due) = rid {
        return event::remove_one(stored, home, due).is_ok();
    }
    for e in stored.children.iter_mut().filter(|c| is_event(c)) {
        e.props.retain(|p| p.name != "STATUS");
        e.props.push(Prop::new("STATUS", "CANCELLED"));
    }
    true
}

/// An `ATTENDEE` line for a new guest.
pub fn attendee(email: &str, name: &str) -> Prop {
    let mut prop = Prop::new("ATTENDEE", format!("mailto:{}", email.trim()));
    if !name.trim().is_empty() {
        prop.params.push(Param {
            name: "CN".into(),
            values: vec![name.trim().to_string()],
        });
    }
    for (k, v) in [
        ("ROLE", "REQ-PARTICIPANT"),
        ("PARTSTAT", "NEEDS-ACTION"),
        ("RSVP", "TRUE"),
    ] {
        prop.params.push(Param {
            name: k.into(),
            values: vec![v.into()],
        });
    }
    prop
}

/// Plain text made safe as a property value.
pub fn text_value(s: &str) -> String {
    escape(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVENT: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\nBEGIN:VEVENT\r\nUID:ev-1\r\nDTSTAMP:20260101T000000Z\r\n\
        DTSTART;TZID=America/New_York:20260302T100000\r\nDTEND;TZID=America/New_York:20260302T110000\r\nSUMMARY:Planning\r\nLOCATION:Room 4\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    fn with_guests() -> Component {
        let mut cal = ical::parse(EVENT).unwrap();
        cal.children[0]
            .props
            .push(attendee("sam@example.com", "Sam Lee"));
        cal.children[0].props.push(attendee("kim@example.com", ""));
        assert!(organize(&mut cal, "Ada", "ada@example.com"));
        cal
    }

    #[test]
    fn an_organiser_is_added_with_the_first_guest_and_dropped_with_the_last() {
        let mut cal = with_guests();
        assert_eq!(organizer(&cal).as_deref(), Some("ada@example.com"));
        assert_eq!(
            guests(&cal),
            vec![
                ("sam@example.com".to_string(), "Sam Lee".to_string()),
                ("kim@example.com".to_string(), String::new())
            ]
        );
        assert!(
            !organize(&mut cal, "Ada", "ada@example.com"),
            "nothing more to do"
        );
        cal.children[0].props.retain(|p| p.name != "ATTENDEE");
        assert!(organize(&mut cal, "Ada", "ada@example.com"));
        assert_eq!(organizer(&cal), None);
    }

    #[test]
    fn invitations_cancellations_and_replies_are_well_formed() {
        let cal = with_guests();
        let req = request(&cal);
        let unfolded = req.replace("\r\n ", "");
        assert!(unfolded.contains("\r\nMETHOD:REQUEST\r\n") && unfolded.contains("ORGANIZER;CN=Ada:mailto:ada@example.com") && unfolded.contains("ATTENDEE;CN=Sam Lee;ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:sam@example.com"), "{req}");
        let parsed = incoming(&req).unwrap();
        assert_eq!(
            (parsed.method.as_str(), parsed.uid.as_str()),
            ("REQUEST", "ev-1")
        );
        assert!(
            parsed.object.get("METHOD").is_none(),
            "stored without METHOD"
        );

        let can = cancel(&cal, None);
        assert!(
            can.contains("METHOD:CANCEL")
                && can.contains("STATUS:CANCELLED")
                && can.contains("SEQUENCE:1")
                && can.contains("UID:ev-1"),
            "{can}"
        );

        // Sam accepts.
        let mut sams = cal.clone();
        event::set_my_status(&mut sams, &["sam@example.com".to_string()], "accepted").unwrap();
        let rep = reply(&sams, "sam@example.com").unwrap();
        let rep = rep.replace("\r\n ", "");
        assert!(
            rep.contains("METHOD:REPLY")
                && rep.contains("PARTSTAT=ACCEPTED")
                && !rep.contains("kim@example.com"),
            "only Sam's line: {rep}"
        );
        assert!(reply(&cal, "nobody@example.com").is_none());

        let (subject, text) = describe(&cal, "invite", chrono_tz::UTC);
        assert!(
            subject.starts_with(
                "Invitation: Planning @ Mon Mar 2, 2026 10:00 – 11:00 (America/New_York)"
            ),
            "{subject}"
        );
        assert!(
            text.contains("Where: Room 4")
                && text.contains("Organiser: Ada <ada@example.com>")
                && text.contains("Sam Lee <sam@example.com>"),
            "{text}"
        );
    }

    #[test]
    fn a_changed_guest_list_is_not_a_changed_event() {
        let cal = with_guests();
        let mut more = cal.clone();
        more.children[0].props.push(attendee("lee@example.com", "Lee"));
        assert_eq!(details(&cal), details(&more));
        let mut moved = cal.clone();
        moved.children[0].props.iter_mut().find(|p| p.name == "LOCATION").unwrap().set_value("Room 5");
        assert_ne!(details(&cal), details(&moved));
    }

    #[test]
    fn arriving_replies_requests_and_cancellations() {
        // The organiser's copy hears Sam's answer; only Sam's line changes.
        let mut mine = with_guests();
        let mut sams = mine.clone();
        event::set_my_status(&mut sams, &["sam@example.com".to_string()], "declined").unwrap();
        let rep = incoming(&reply(&sams, "sam@example.com").unwrap()).unwrap();
        assert!(
            !apply_reply(&mut mine, &rep.object, "kim@example.com"),
            "a reply counts only from the guest it names"
        );
        assert!(apply_reply(&mut mine, &rep.object, "sam@example.com"));
        assert_eq!(
            event::my_status(&mine.children[0], &["sam@example.com".to_string()]).as_deref(),
            Some("declined")
        );
        assert_eq!(
            event::my_status(&mine.children[0], &["kim@example.com".to_string()]).as_deref(),
            Some("needs-action")
        );

        // A guest's copy: a new invitation, then an update of the same
        // version keeps the answer, then an older one is ignored.
        let me = vec!["kim@example.com".to_string()];
        let invite = incoming(&request(&with_guests())).unwrap();
        let mut stored = apply_request(None, &invite.object, &me).unwrap();
        event::set_my_status(&mut stored, &me, "tentative").unwrap();
        let again = apply_request(Some(&stored), &invite.object, &me).unwrap();
        assert_eq!(
            event::my_status(&again.children[0], &me).as_deref(),
            Some("tentative")
        );
        let mut newer = with_guests();
        newer.children[0].props.push(Prop::new("SEQUENCE", "2"));
        let stored = apply_request(Some(&again), &newer, &me).unwrap();
        assert!(
            apply_request(Some(&stored), &invite.object, &me).is_none(),
            "an older version is ignored"
        );

        // Cancelled by the organiser: struck through, not deleted.
        let mut stored = stored;
        let can = incoming(&cancel(&stored, None)).unwrap();
        assert!(apply_cancel(&mut stored, &can.object, chrono_tz::UTC));
        assert_eq!(stored.children[0].text("STATUS"), "CANCELLED");
    }
}
