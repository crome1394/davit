//! Birthdays and anniversaries from the contacts, as dates and as events.
//!
//! The birthday calendar that phones sync is worked out from the contacts
//! each time it is asked for. Nothing of it is stored, so it can never
//! disagree with them, and nothing written to it could be kept: `caldav.rs`
//! offers it read-only. An event's text depends only on the contact's name
//! and date and the reminder settings, so its `ETag` changes exactly when a
//! phone has something new to fetch.

use anyhow::Result;
use chrono::{NaiveDate, NaiveTime, Timelike};
use rusqlite::Connection;
use serde_json::Value;

use crate::ical::Component;
use crate::vcard::{self, Prop, escape};
use crate::{auth, cal, contact, db};

/// The calendar's place in the account's own folder. A calendar someone made
/// under this name wins over it.
pub const SLUG: &str = "contact-birthdays";
const COLOR: &str = "#33B679";
/// The most days ahead a reminder can be set.
const MAX_AHEAD: i64 = 30;
/// A series starts no earlier than this: calendar apps are not made for
/// events of the 19th century.
const FIRST_YEAR: i32 = 1970;

/// A birthday or anniversary a contact holds.
pub struct Dated {
    /// `birthday` or `anniversary`.
    pub kind: String,
    pub contact_id: i64,
    pub name: String,
    /// The year it began, when the contact says.
    pub year: Option<i32>,
    month: u32,
    day: u32,
    /// Tells this date from every other one of the account, and stays the
    /// same when the name or the date is corrected.
    key: String,
    modified: i64,
}

impl Dated {
    /// The day it falls on in `year`: a 29 February on the 28th in others.
    pub fn in_year(&self, year: i32) -> Option<NaiveDate> {
        NaiveDate::from_ymd_opt(year, self.month, self.day).or_else(|| self.leap().then(|| NaiveDate::from_ymd_opt(year, 2, 28)).flatten())
    }

    fn leap(&self) -> bool {
        (self.month, self.day) == (2, 29)
    }
}

/// Every birthday and anniversary in the account's address books.
pub fn dates(conn: &Connection, user: &db::User) -> Result<Vec<Dated>> {
    let mut out = Vec::new();
    for book in db::books(conn, user.id)? {
        for card in db::cards(conn, book.id)? {
            if card.is_group || !card.vcard.contains("BDAY") && !card.vcard.to_ascii_uppercase().contains("ANNIVERSARY") && !card.vcard.contains("X-ABDATE") {
                continue;
            }
            let Ok(parsed) = vcard::parse_one(&card.vcard) else { continue };
            let view = contact::view(&parsed);
            for (nth, item) in view.dates.iter().filter(|d| matches!(d.r#type.as_str(), "birthday" | "anniversary")).enumerate() {
                let v = item.value.trim();
                let (year, rest) = match v.strip_prefix("--") {
                    Some(md) => (None, md),
                    None => (v.get(..4).and_then(|y| y.parse::<i32>().ok()), v.get(5..).unwrap_or("")),
                };
                let mut md = rest.split('-').map(str::parse::<u32>);
                let (Some(Ok(month)), Some(Ok(day))) = (md.next(), md.next()) else { continue };
                out.push(Dated {
                    kind: item.r#type.clone(),
                    contact_id: card.id,
                    name: card.name.clone(),
                    year,
                    month,
                    day,
                    key: auth::sha256_hex(&format!("{}\n{}\n{nth}", book.id, card.uid))[..32].to_string(),
                    modified: card.modified,
                });
            }
        }
    }
    Ok(out)
}

/// When a phone reminds of a birthday.
#[derive(Clone, Copy)]
pub struct Remind {
    at: NaiveTime,
    /// Also this many days ahead, at the same time; 0 for not.
    ahead: i64,
}

fn alarm(minutes_after_midnight: i64, title: &str) -> Component {
    let trigger = if minutes_after_midnight < 0 { format!("-PT{}M", -minutes_after_midnight) } else { format!("PT{minutes_after_midnight}M") };
    Component {
        name: "VALARM".into(),
        props: vec![Prop::new("ACTION", "DISPLAY"), Prop::new("TRIGGER", trigger), Prop::new("DESCRIPTION", escape(title))],
        children: Vec::new(),
    }
}

/// The date as an all-day event that comes back every year. `None` for a
/// date no calendar has, such as 31 April.
pub fn event(d: &Dated, remind: Option<Remind>) -> Option<Component> {
    let start = d.in_year(d.year.unwrap_or(FIRST_YEAR).max(FIRST_YEAR))?;
    let what = if d.kind == "birthday" { "birthday" } else { "anniversary" };
    let title = match d.year {
        Some(y) => format!("{}'s {what} ({y})", d.name),
        None => format!("{}'s {what}", d.name),
    };
    let day = |d: NaiveDate| d.format("%Y%m%d").to_string();
    let mut children = Vec::new();
    if let Some(r) = remind {
        let at = i64::from(r.at.num_seconds_from_midnight() / 60);
        children.push(alarm(at, &title));
        if r.ahead > 0 {
            children.push(alarm(at - r.ahead * 24 * 60, &title));
        }
    }
    Some(Component {
        name: "VEVENT".into(),
        props: vec![
            Prop::new("UID", format!("{}@birthdays.davit", d.key)),
            // Required, but this event has no moment it was written: a fixed
            // one keeps the text, and so the ETag, from changing by itself.
            Prop::new("DTSTAMP", "19700101T000000Z"),
            Prop::new("DTSTART", day(start)).with_param("VALUE", "DATE"),
            Prop::new("DTEND", day(start.succ_opt()?)).with_param("VALUE", "DATE"),
            // The last day of February is the 28th or the 29th, as the year has it.
            Prop::new("RRULE", if d.leap() { "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=-1" } else { "FREQ=YEARLY" }),
            Prop::new("SUMMARY", escape(&title)),
            Prop::new("TRANSP", "TRANSPARENT"),
        ],
        children,
    })
}

// ---------------------------------------------------------- the calendar

/// What the account chose under Settings → Notifications: whether phones
/// are offered the calendar at all, and its reminders.
struct Choice {
    offered: bool,
    remind: Option<Remind>,
}

fn choice(user: &db::User) -> Choice {
    let settings: Value = serde_json::from_str(&user.settings).unwrap_or_default();
    // The time is the one browser reminders use too.
    let at = settings["birthdayTime"].as_str().and_then(|t| NaiveTime::parse_from_str(t, "%H:%M").ok());
    Choice {
        offered: settings["birthdayCalendar"].as_bool().unwrap_or(false),
        remind: settings["birthdayAlarm"].as_bool().unwrap_or(true).then(|| Remind {
            at: at.unwrap_or_else(|| NaiveTime::from_hms_opt(9, 0, 0).unwrap_or_default()),
            ahead: settings["birthdayAhead"].as_i64().unwrap_or(0).clamp(0, MAX_AHEAD),
        }),
    }
}

/// The birthday calendar and its events, if the account offers it.
pub fn calendar(conn: &Connection, user: &db::User) -> Result<Option<(cal::Calendar, Vec<cal::Event>)>> {
    let choice = choice(user);
    if !choice.offered {
        return Ok(None);
    }
    let mut events = Vec::new();
    for d in dates(conn, user)? {
        let Some(event) = event(&d, choice.remind) else { continue };
        let summary = event.text("SUMMARY");
        let uid = event.text("UID");
        let ical = Component {
            name: "VCALENDAR".into(),
            // No version number: an upgrade is no reason to fetch it all again.
            props: vec![Prop::new("VERSION", "2.0"), Prop::new("PRODID", "-//Davit//Birthdays//EN")],
            children: vec![event],
        }
        .to_text();
        events.push(cal::Event { id: 0, cal_id: 0, href: format!("{}.ics", d.key), uid, etag: vcard::etag(&ical), ical, summary, modified: d.modified });
    }
    let calendar = cal::Calendar {
        id: 0,
        user_id: user.id,
        slug: SLUG.into(),
        name: "Birthdays".into(),
        description: "Birthdays and anniversaries from your contacts. Change them there.".into(),
        color: COLOR.into(),
        timezone: String::new(),
        rev: 0,
    };
    Ok(Some((calendar, events)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ical;
    use chrono::{TimeZone, Utc};

    fn dated(year: Option<i32>, month: u32, day: u32) -> Dated {
        Dated { kind: "birthday".into(), contact_id: 1, name: "Ada; Lovelace".into(), year, month, day, key: "k".into(), modified: 0 }
    }

    fn falls_on(event: Component, from: i32, to: i32) -> Vec<String> {
        let cal = Component { name: "VCALENDAR".into(), props: Vec::new(), children: vec![event] };
        let at = |y| Utc.with_ymd_and_hms(y, 1, 1, 0, 0, 0).unwrap();
        ical::occurrences(&cal, at(from), at(to), chrono_tz::UTC).iter().map(|o| o.start.format("%Y-%m-%d").to_string()).collect()
    }

    #[test]
    fn a_birthday_comes_back_every_year() {
        let e = event(&dated(Some(1990), 12, 10), None).unwrap();
        assert_eq!((e.text("SUMMARY").as_str(), e.children.len()), ("Ada; Lovelace's birthday (1990)", 0));
        assert_eq!(falls_on(e, 2026, 2028), ["2026-12-10", "2027-12-10"]);
    }

    #[test]
    fn a_leap_day_is_kept_on_the_28th_in_other_years() {
        assert_eq!(falls_on(event(&dated(None, 2, 29), None).unwrap(), 2027, 2030), ["2027-02-28", "2028-02-29", "2029-02-28"]);
    }

    #[test]
    fn a_long_ago_year_is_named_but_not_where_the_series_starts() {
        let e = event(&dated(Some(1815), 12, 10), None).unwrap();
        assert_eq!((e.text("DTSTART").as_str(), e.text("SUMMARY").as_str()), ("19701210", "Ada; Lovelace's birthday (1815)"));
    }

    #[test]
    fn a_date_no_calendar_has_is_left_out() {
        assert!(event(&dated(None, 4, 31), None).is_none() && event(&dated(None, 13, 1), None).is_none());
    }

    #[test]
    fn reminders_come_on_the_day_and_ahead_of_it() {
        let remind = Remind { at: NaiveTime::from_hms_opt(9, 30, 0).unwrap(), ahead: 1 };
        let e = event(&dated(None, 6, 1), Some(remind)).unwrap();
        let triggers: Vec<String> = e.children.iter().map(|a| a.text("TRIGGER")).collect();
        assert_eq!(triggers, ["PT570M", "-PT870M"], "9:30 that day, and 14.5 hours before it begins");
    }
}
