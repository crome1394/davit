//! Events as the web calendar edits them: the fields of its form (`View`),
//! read from a `VEVENT` and written back into one.
//!
//! As with contacts, an edit patches. `apply` compares the form against
//! what the event already says and rewrites only the lines whose meaning
//! changed, so everything a phone wrote that the form does not show
//! (attendees, attachments, an app's own `X-` lines) stays as it was.
//!
//! A repeating event can be changed three ways, as calendar apps offer:
//! every occurrence (`edit_all`), one (`edit_one`, a changed copy beside
//! the series), or one and those after it (`split_at`, which ends the
//! series there and starts a new one).

use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::ical::{self, Component, When};
use crate::vcard::{Prop, escape, unescape};

/// How an event repeats, as far as the form can express it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Repeat {
    /// `daily`, `weekly`, `monthly` or `yearly`.
    pub freq: String,
    pub interval: u32,
    /// Weekly: the days, as `MO` … `SU`. Empty means the start's weekday.
    pub days: Vec<String>,
    /// Monthly: `""` for the same date each month, or a position such as
    /// `2TU` (second Tuesday) or `-1FR` (last Friday).
    pub position: String,
    /// `never`, `count` or `until`.
    pub ends: String,
    pub count: u32,
    /// The last day, `YYYY-MM-DD`.
    pub until: String,
    /// The rule uses something the form cannot show. It is kept as it is
    /// unless the form sends a different, plain rule.
    pub custom: bool,
    /// The rule as stored, for display.
    pub rule: String,
}

/// Someone invited to an event.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Guest {
    pub email: String,
    pub name: String,
    /// `needs-action`, `accepted`, `declined` or `tentative`; set by the
    /// guest's answer, not by the form.
    pub status: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct View {
    pub title: String,
    pub location: String,
    pub description: String,
    pub url: String,
    pub all_day: bool,
    /// `YYYY-MM-DDTHH:MM` on the clock of `timezone`, or `YYYY-MM-DD` for a
    /// whole-day event.
    pub start: String,
    /// The same form. For a whole-day event this is its last day.
    pub end: String,
    /// IANA name. An event stored without a zone is shown in the reader's.
    pub timezone: String,
    pub repeat: Option<Repeat>,
    /// Minutes before the start.
    pub reminders: Vec<i64>,
    /// Counts as busy time (as opposed to "free").
    pub busy: bool,
    /// `confirmed`, `tentative` or `cancelled`.
    pub status: String,
    /// The event's own colour, a CSS colour name as RFC 7986 asks (phones
    /// show it too); empty for the calendar's colour.
    pub color: String,
    pub guests: Vec<Guest>,
    /// The organiser's address (read only: set by the server).
    pub organizer: String,
}

const LOCAL: &str = "%Y-%m-%dT%H:%M";
const DAY: &str = "%Y-%m-%d";

fn zone_of(when: When, home: Tz) -> Tz {
    match when {
        When::Zoned(_, tz) => tz,
        When::Utc(_) | When::Date(_) | When::Floating(_) => home,
    }
}

/// How long the event lasts, read the way `ical` reads it.
fn span(event: &Component, start: When, home: Tz) -> Duration {
    if let Some(end) = event.get("DTEND").and_then(ical::when) {
        let d = end.utc(home) - start.utc(home);
        if d >= Duration::zero() {
            return d;
        }
    }
    event
        .get("DURATION")
        .and_then(|p| ical::parse_duration(&p.value))
        .filter(|d| *d >= Duration::zero())
        .unwrap_or_else(|| if start.is_date() { Duration::days(1) } else { Duration::zero() })
}

// ------------------------------------------------------------- repeats

const WEEKDAYS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

fn read_repeat(rule: &str) -> Repeat {
    let mut r = Repeat { interval: 1, ends: "never".into(), rule: rule.trim().to_string(), ..Repeat::default() };
    for part in rule.split(';').filter(|p| !p.trim().is_empty()) {
        let Some((key, value)) = part.split_once('=') else {
            r.custom = true;
            continue;
        };
        let value = value.trim();
        match key.trim().to_ascii_uppercase().as_str() {
            "FREQ" => {
                r.freq = value.to_ascii_lowercase();
                r.custom |= !matches!(r.freq.as_str(), "daily" | "weekly" | "monthly" | "yearly");
            }
            "INTERVAL" => match value.parse() {
                Ok(n) if n >= 1 => r.interval = n,
                _ => r.custom = true,
            },
            "COUNT" => match value.parse() {
                Ok(n) => {
                    r.count = n;
                    r.ends = "count".into();
                }
                Err(_) => r.custom = true,
            },
            "UNTIL" => match NaiveDate::parse_from_str(value.get(..8).unwrap_or(""), "%Y%m%d") {
                Ok(d) => {
                    r.until = d.format(DAY).to_string();
                    r.ends = "until".into();
                }
                Err(_) => r.custom = true,
            },
            "BYDAY" => {
                let days: Vec<String> = value.split(',').map(|d| d.trim().to_ascii_uppercase()).collect();
                if days.iter().all(|d| WEEKDAYS.contains(&d.as_str())) {
                    r.days = days;
                } else if days.len() == 1 && days[0].len() > 2 && WEEKDAYS.contains(&&days[0][days[0].len() - 2..]) {
                    r.position.clone_from(&days[0]);
                } else {
                    r.custom = true;
                }
            }
            // Written by many apps and changing nothing the form shows.
            "WKST" => {}
            // The same date each month or year is what a plain rule means
            // anyway; anything else here is beyond the form.
            "BYMONTHDAY" | "BYMONTH" => r.custom |= value.contains(','),
            _ => r.custom = true,
        }
    }
    // Days make sense on a weekly rule and a position on a monthly one.
    r.custom |= (!r.days.is_empty() && r.freq != "weekly") || (!r.position.is_empty() && r.freq != "monthly");
    r
}

/// The form's rule as an `RRULE` value. `utc_until` says whether the limit
/// must be written in UTC (the start has a zone) or as a bare date.
fn write_repeat(r: &Repeat, whole_day: bool, utc_until: bool) -> Result<String, String> {
    let freq = match r.freq.as_str() {
        "daily" | "weekly" | "monthly" | "yearly" => r.freq.to_ascii_uppercase(),
        other => return Err(format!("An event cannot repeat \"{other}\".")),
    };
    let mut out = format!("FREQ={freq}");
    if r.interval > 1 {
        out.push_str(&format!(";INTERVAL={}", r.interval.min(999)));
    }
    if r.freq == "weekly" && !r.days.is_empty() {
        if !r.days.iter().all(|d| WEEKDAYS.contains(&d.as_str())) {
            return Err("Choose the days of the week from the list.".into());
        }
        out.push_str(&format!(";BYDAY={}", r.days.join(",")));
    }
    if r.freq == "monthly" && !r.position.is_empty() {
        let (n, day) = r.position.split_at(r.position.len().saturating_sub(2));
        if !WEEKDAYS.contains(&day) || !matches!(n, "1" | "2" | "3" | "4" | "-1") {
            return Err("Choose which weekday of the month from the list.".into());
        }
        out.push_str(&format!(";BYDAY={}", r.position));
    }
    match r.ends.as_str() {
        "count" if r.count >= 1 => out.push_str(&format!(";COUNT={}", r.count.min(9999))),
        "count" => return Err("Say how many times the event repeats.".into()),
        "until" => {
            let day = NaiveDate::parse_from_str(&r.until, DAY).map_err(|_| "Choose the day the repeating ends.".to_string())?;
            out.push_str(&format!(";UNTIL={}", day.format("%Y%m%d")));
            if !whole_day {
                // Through the end of that day.
                out.push_str(if utc_until { "T235959Z" } else { "T235959" });
            }
        }
        _ => {}
    }
    Ok(out)
}

// --------------------------------------------------------------- reading

/// Minutes before the start, for an alarm the form can show: one set
/// relative to the start, before it or at it.
pub fn reminder_minutes(alarm: &Component) -> Option<i64> {
    let trigger = alarm.get("TRIGGER")?;
    if trigger.param("RELATED").is_some_and(|p| p.values.iter().any(|v| v.eq_ignore_ascii_case("END"))) {
        return None;
    }
    let before = -ical::parse_duration(&trigger.value)?;
    (before >= Duration::zero() && before.num_seconds() % 60 == 0).then(|| before.num_minutes())
}

pub fn view(event: &Component, home: Tz) -> View {
    let start = event.get("DTSTART").and_then(ical::when);
    let mut v = View {
        title: event.text("SUMMARY"),
        location: event.text("LOCATION"),
        description: event.text("DESCRIPTION"),
        url: event.text("URL"),
        busy: !event.text("TRANSP").trim().eq_ignore_ascii_case("TRANSPARENT"),
        status: match event.text("STATUS").trim().to_ascii_lowercase().as_str() {
            "tentative" => "tentative".into(),
            "cancelled" => "cancelled".into(),
            _ => "confirmed".into(),
        },
        repeat: event.get("RRULE").map(|p| read_repeat(&p.value)),
        color: event.text("COLOR").trim().to_ascii_lowercase(),
        organizer: event.get("ORGANIZER").map(address).unwrap_or_default(),
        guests: {
            let org = event.get("ORGANIZER").map(address);
            event
                .all("ATTENDEE")
                .filter(|a| Some(address(a)) != org)
                .map(|a| Guest { email: address(a), name: a.param("CN").and_then(|p| p.values.first()).cloned().unwrap_or_default(), status: partstat(a) })
                .collect()
        },
        reminders: event.children_named("VALARM").filter_map(reminder_minutes).collect(),
        ..View::default()
    };
    v.reminders.sort_unstable();
    v.reminders.dedup();
    let Some(start) = start else { return v };
    let length = span(event, start, home);
    match start {
        When::Date(day) => {
            v.all_day = true;
            v.start = day.format(DAY).to_string();
            let days = length.num_days().max(1);
            v.end = (day + Duration::days(days - 1)).format(DAY).to_string();
            v.timezone = home.name().to_string();
        }
        timed => {
            let zone = zone_of(timed, home);
            let begins = timed.utc(home).with_timezone(&zone);
            v.start = begins.format(LOCAL).to_string();
            v.end = (begins + length).format(LOCAL).to_string();
            v.timezone = zone.name().to_string();
        }
    }
    v
}

// --------------------------------------------------------------- writing

fn set_text(event: &mut Component, name: &str, value: &str) {
    let value = value.trim();
    let at = event.props.iter().position(|p| p.name == name);
    match (at, value.is_empty()) {
        (Some(_), true) => event.props.retain(|p| p.name != name),
        (Some(i), false) => event.props[i].set_value(escape(value)),
        (None, false) => event.props.push(Prop::new(name, escape(value))),
        (None, true) => {}
    }
}

fn replace(event: &mut Component, prop: Prop) {
    let name = prop.name.clone();
    match event.props.iter().position(|p| p.name == name) {
        Some(i) => {
            event.props[i] = prop;
            // A property may appear once; drop any stray second one.
            let mut seen = false;
            event.props.retain(|p| p.name != name || !std::mem::replace(&mut seen, true));
        }
        None => event.props.push(prop),
    }
}

fn day_prop(name: &str, day: NaiveDate) -> Prop {
    Prop::new(name, day.format("%Y%m%d").to_string()).with_param("VALUE", "DATE")
}

/// A clock time in `zone` as a property: `…Z` for UTC, `TZID=` otherwise.
fn time_prop(name: &str, local: NaiveDateTime, zone: Tz) -> Prop {
    let text = local.format("%Y%m%dT%H%M%S").to_string();
    if zone == chrono_tz::UTC { Prop::new(name, format!("{text}Z")) } else { Prop::new(name, text).with_param("TZID", zone.name()) }
}

/// The form's start and end as the two properties, checked.
fn times(new: &View, home: Tz) -> Result<(Prop, Prop), String> {
    if new.all_day {
        let first = NaiveDate::parse_from_str(new.start.get(..10).unwrap_or(""), DAY).map_err(|_| "Choose the day the event starts.".to_string())?;
        let last = NaiveDate::parse_from_str(new.end.get(..10).unwrap_or(""), DAY).unwrap_or(first);
        if last < first {
            return Err("The event ends before it starts.".into());
        }
        // The stored end is the day after the last day.
        return Ok((day_prop("DTSTART", first), day_prop("DTEND", last + Duration::days(1))));
    }
    let zone: Tz = if new.timezone.trim().is_empty() { home } else { new.timezone.trim().parse().map_err(|_| format!("\"{}\" is not a time zone Davit knows.", new.timezone))? };
    let start = NaiveDateTime::parse_from_str(&new.start, LOCAL).map_err(|_| "Choose when the event starts.".to_string())?;
    let end = NaiveDateTime::parse_from_str(&new.end, LOCAL).unwrap_or(start);
    if end < start {
        return Err("The event ends before it starts.".into());
    }
    Ok((time_prop("DTSTART", start, zone), time_prop("DTEND", end, zone)))
}

fn alarm(minutes: i64, title: &str) -> Component {
    Component {
        name: "VALARM".into(),
        props: vec![
            Prop::new("ACTION", "DISPLAY"),
            Prop::new("TRIGGER", if minutes == 0 { "PT0M".to_string() } else { format!("-PT{minutes}M") }),
            Prop::new("DESCRIPTION", escape(if title.trim().is_empty() { "Reminder" } else { title.trim() })),
        ],
        children: Vec::new(),
    }
}

fn stamp(event: &mut Component, moved: bool) {
    let now = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    replace(event, Prop::new("DTSTAMP", now.clone()));
    replace(event, Prop::new("LAST-MODIFIED", now));
    if moved {
        // Tells other calendars that this is a newer plan, not a touch-up.
        let next = event.text("SEQUENCE").trim().parse::<u32>().unwrap_or(0) + 1;
        replace(event, Prop::new("SEQUENCE", next.to_string()));
    }
}

/// Writes the form into `event`, touching only what differs from what the
/// event already says. `with_repeat` is false for one changed occurrence,
/// which has no rule of its own.
fn apply_to(event: &mut Component, home: Tz, new: &View, with_repeat: bool) -> Result<(), String> {
    let old = view(event, home);
    let (start, end) = times(new, home)?;
    let mut moved = false;
    if (old.all_day, &old.start, &old.end, &old.timezone) != (new.all_day, &new.start, &new.end, &new.timezone)
        // An event without a readable start gets the form's, whatever it says.
        || event.get("DTSTART").and_then(ical::when).is_none()
    {
        replace(event, start);
        replace(event, end);
        // The end is now stated outright.
        event.props.retain(|p| p.name != "DURATION");
        moved = true;
    }
    if old.title != new.title {
        set_text(event, "SUMMARY", &new.title);
    }
    if old.location != new.location {
        set_text(event, "LOCATION", &new.location);
    }
    if old.description != new.description {
        set_text(event, "DESCRIPTION", &new.description);
    }
    if old.url != new.url {
        set_text(event, "URL", &new.url);
    }
    if old.color != new.color {
        let color = new.color.trim().to_ascii_lowercase();
        let plain_name = color.len() <= 24 && color.chars().all(|c| c.is_ascii_lowercase());
        if !color.is_empty() && !plain_name {
            return Err("Choose the colour from the list.".into());
        }
        set_text(event, "COLOR", &color);
    }
    let emails = |g: &[Guest]| {
        let mut v: Vec<String> = g.iter().map(|x| x.email.trim().to_ascii_lowercase()).collect();
        v.sort();
        v.dedup();
        v
    };
    if emails(&old.guests) != emails(&new.guests) {
        let wanted = emails(&new.guests);
        if let Some(bad) = wanted.iter().find(|w| !(w.len() <= 254 && w.contains('@') && !w.contains(char::is_whitespace))) {
            return Err(format!("{bad} is not an email address."));
        }
        let org = event.get("ORGANIZER").map(address);
        // Guests no longer wanted go; those still wanted keep their line
        // (and their answer); new ones are added.
        event.props.retain(|p| p.name != "ATTENDEE" || Some(address(p)) == org || wanted.contains(&address(p)));
        let have: Vec<String> = event.all("ATTENDEE").map(address).collect();
        for g in &new.guests {
            let email = g.email.trim().to_ascii_lowercase();
            if !have.contains(&email) && !event.all("ATTENDEE").any(|a| address(a) == email) {
                event.props.push(crate::itip::attendee(&email, &g.name));
            }
        }
    }
    if old.busy != new.busy {
        set_text(event, "TRANSP", if new.busy { "OPAQUE" } else { "TRANSPARENT" });
    }
    if old.status != new.status {
        match new.status.as_str() {
            "confirmed" | "tentative" | "cancelled" => set_text(event, "STATUS", &new.status.to_ascii_uppercase()),
            _ => return Err("Choose the status from the list.".into()),
        }
    }
    let mut wanted = new.reminders.clone();
    wanted.retain(|m| (0..=40320).contains(m));
    wanted.sort_unstable();
    wanted.dedup();
    if old.reminders != wanted {
        // Alarms the form cannot show (an email, a fixed time) are kept, and
        // so is each one that is still wanted, as the phone wrote it.
        event.children.retain(|c| c.name != "VALARM" || reminder_minutes(c).is_none_or(|m| wanted.contains(&m)));
        event.children.extend(wanted.iter().filter(|m| !old.reminders.contains(m)).map(|m| alarm(*m, &new.title)));
    }
    if with_repeat && old.repeat != new.repeat {
        match &new.repeat {
            // Still marked custom: the form showed it and left it alone.
            Some(r) if r.custom => {}
            Some(r) => {
                let zoned = !new.all_day && event.get("DTSTART").is_some_and(|p| p.param("TZID").is_some() || p.value.trim().ends_with(['Z', 'z']));
                replace(event, Prop::new("RRULE", write_repeat(r, new.all_day, zoned)?));
                moved = true;
            }
            None => {
                event.props.retain(|p| !matches!(p.name.as_str(), "RRULE" | "RDATE" | "EXDATE"));
                moved = true;
            }
        }
    }
    stamp(event, moved);
    Ok(())
}

/// A new calendar object holding one event made from the form.
pub fn create(new: &View, home: Tz) -> Result<Component, String> {
    let mut event = Component { name: "VEVENT".into(), ..Component::default() };
    event.props.push(Prop::new("UID", uuid::Uuid::new_v4().to_string()));
    apply_to(&mut event, home, new, true)?;
    Ok(Component {
        name: "VCALENDAR".into(),
        props: vec![Prop::new("VERSION", "2.0"), Prop::new("PRODID", concat!("-//Davit//", env!("CARGO_PKG_VERSION"), "//EN"))],
        children: vec![event],
    })
}

// ----------------------------------------------------- repeating events

fn is_event(c: &Component) -> bool {
    c.name == "VEVENT"
}

/// The event itself, as opposed to changed copies of its occurrences.
fn main_index(calendar: &Component) -> Option<usize> {
    calendar
        .children
        .iter()
        .position(|c| is_event(c) && c.get("RECURRENCE-ID").is_none())
        .or_else(|| calendar.children.iter().position(is_event))
}

fn due_of(event: &Component, home: Tz) -> Option<DateTime<Utc>> {
    event.get("RECURRENCE-ID").and_then(ical::when).map(|w| w.utc(home))
}

fn changed_index(calendar: &Component, home: Tz, due: DateTime<Utc>) -> Option<usize> {
    calendar.children.iter().position(|c| is_event(c) && due_of(c, home) == Some(due))
}

/// An occurrence's moment written the way the series writes its start:
/// a date for whole days, the same zone otherwise.
fn like_start(name: &str, at: DateTime<Utc>, start: When, home: Tz) -> Prop {
    match start {
        When::Date(_) => day_prop(name, at.with_timezone(&home).date_naive()),
        When::Utc(_) => time_prop(name, at.naive_utc(), chrono_tz::UTC),
        When::Zoned(_, tz) => time_prop(name, at.with_timezone(&tz).naive_local(), tz),
        When::Floating(_) => Prop::new(name, at.with_timezone(&home).format("%Y%m%dT%H%M%S").to_string()),
    }
}

/// The form for the editor: the event, or one occurrence of it (the
/// changed copy if there is one, otherwise the series moved to that day).
pub fn view_at(calendar: &Component, home: Tz, due: Option<DateTime<Utc>>) -> Option<View> {
    let main = &calendar.children[main_index(calendar)?];
    let Some(due) = due else { return Some(view(main, home)) };
    if let Some(i) = changed_index(calendar, home, due) {
        let mut v = view(&calendar.children[i], home);
        v.repeat = view(main, home).repeat;
        return Some(v);
    }
    let start = main.get("DTSTART").and_then(ical::when)?;
    let mut copy = main.clone();
    let length = span(main, start, home);
    replace(&mut copy, like_start("DTSTART", due, start, home));
    replace(&mut copy, like_start("DTEND", due + length, start, home));
    copy.props.retain(|p| p.name != "DURATION");
    Some(view(&copy, home))
}

/// Changes the event, every occurrence of it. When the start moves, the
/// dates the series skips and its changed occurrences move with it, so
/// they still name the occurrences they did.
pub fn edit_all(calendar: &mut Component, home: Tz, new: &View) -> Result<(), String> {
    let at = main_index(calendar).ok_or("That event cannot be read.")?;
    let before = calendar.children[at].get("DTSTART").and_then(ical::when);
    apply_to(&mut calendar.children[at], home, new, true)?;
    let after = calendar.children[at].get("DTSTART").and_then(ical::when);
    let (Some(before), Some(after)) = (before, after) else { return Ok(()) };
    let shift = after.utc(home) - before.utc(home);
    if shift.is_zero() && before.is_date() == after.is_date() {
        return Ok(());
    }
    let skipped: Vec<DateTime<Utc>> = calendar.children[at].all("EXDATE").flat_map(ical::whens).map(|w| w.utc(home) + shift).collect();
    let main = &mut calendar.children[at];
    main.props.retain(|p| p.name != "EXDATE");
    for day in skipped {
        main.props.push(like_start("EXDATE", day, after, home));
    }
    for (i, child) in calendar.children.iter_mut().enumerate() {
        if i != at
            && is_event(child)
            && let Some(due) = due_of(child, home)
        {
            replace(child, like_start("RECURRENCE-ID", due + shift, after, home));
        }
    }
    Ok(())
}

/// Changes one occurrence, leaving the series as it is.
pub fn edit_one(calendar: &mut Component, home: Tz, due: DateTime<Utc>, new: &View) -> Result<(), String> {
    if let Some(i) = changed_index(calendar, home, due) {
        return apply_to(&mut calendar.children[i], home, new, false);
    }
    let main = &calendar.children[main_index(calendar).ok_or("That event cannot be read.")?];
    let start = main.get("DTSTART").and_then(ical::when).ok_or("That event has no start.")?;
    let mut copy = main.clone();
    copy.props.retain(|p| !matches!(p.name.as_str(), "RRULE" | "RDATE" | "EXDATE"));
    copy.props.push(like_start("RECURRENCE-ID", due, start, home));
    apply_to(&mut copy, home, new, false)?;
    calendar.children.push(copy);
    Ok(())
}

/// Ends the series just before the occurrence due at `due`. Changed
/// occurrences and skipped dates from then on are dropped with it.
/// Returns how many occurrences the shortened series still has; zero
/// means nothing is left of it.
fn end_before(calendar: &mut Component, home: Tz, due: DateTime<Utc>) -> Result<usize, String> {
    let at = main_index(calendar).ok_or("That event cannot be read.")?;
    let start = calendar.children[at].get("DTSTART").and_then(ical::when).ok_or("That event has no start.")?;
    let far = start.utc(home) - Duration::days(1);
    let kept = ical::occurrences(calendar, far, due, home).into_iter().filter(|o| o.recurrence.is_some_and(|r| r < due) || o.start < due).count();
    let last = due - Duration::seconds(1);
    let limit = match start {
        When::Date(_) => last.with_timezone(&home).format("%Y%m%d").to_string(),
        When::Floating(_) => last.with_timezone(&home).format("%Y%m%dT%H%M%S").to_string(),
        When::Utc(_) | When::Zoned(..) => last.format("%Y%m%dT%H%M%SZ").to_string(),
    };
    let main = &mut calendar.children[at];
    for rule in main.props.iter_mut().filter(|p| p.name == "RRULE") {
        let mut parts: Vec<String> =
            rule.value.split(';').filter(|p| !matches!(p.split('=').next().unwrap_or("").trim().to_ascii_uppercase().as_str(), "COUNT" | "UNTIL" | "")).map(str::to_string).collect();
        parts.push(format!("UNTIL={limit}"));
        rule.set_value(parts.join(";"));
    }
    let later = |p: &Prop| ical::whens(p).iter().all(|w| w.utc(home) >= due);
    main.props.retain(|p| !(matches!(p.name.as_str(), "EXDATE" | "RDATE") && later(p)));
    stamp(main, true);
    calendar.children.retain(|c| !is_event(c) || due_of(c, home).is_none_or(|d| d < due));
    Ok(kept)
}

/// Changes the occurrence due at `due` and every one after it: the series
/// ends just before, and the returned calendar object is a new series
/// starting there, made from the form.
pub fn split_at(calendar: &mut Component, home: Tz, due: DateTime<Utc>, new: &View) -> Result<Component, String> {
    let at = main_index(calendar).ok_or("That event cannot be read.")?;
    let mut next = calendar.children[at].clone();
    let total = view(&next, home).repeat.filter(|r| r.ends == "count").map(|r| r.count);
    let kept = end_before(calendar, home, due)?;
    next.props.retain(|p| !matches!(p.name.as_str(), "UID" | "EXDATE" | "RDATE" | "RECURRENCE-ID" | "SEQUENCE"));
    next.props.insert(0, Prop::new("UID", uuid::Uuid::new_v4().to_string()));
    let mut form = new.clone();
    // "Ten times" in all: the new series gets what the old one has left.
    if let (Some(total), Some(r)) = (total, form.repeat.as_mut())
        && r.ends == "count"
        && r.count == total
    {
        r.count = total.saturating_sub(u32::try_from(kept).unwrap_or(u32::MAX)).max(1);
    }
    apply_to(&mut next, home, &form, true)?;
    let mut object = Component { name: "VCALENDAR".into(), props: calendar.props.clone(), children: Vec::new() };
    // Zone definitions travel with the event that names them.
    object.children.extend(calendar.children.iter().filter(|c| c.name == "VTIMEZONE").cloned());
    object.children.push(next);
    Ok(object)
}

/// The `RECURRENCE-ID` that names the occurrence due at `due`.
pub fn occurrence_id(calendar: &Component, home: Tz, due: DateTime<Utc>) -> Option<Prop> {
    let start = calendar.children.get(main_index(calendar)?)?.get("DTSTART").and_then(ical::when)?;
    Some(like_start("RECURRENCE-ID", due, start, home))
}

/// Removes one occurrence: the series skips that date from now on.
pub fn remove_one(calendar: &mut Component, home: Tz, due: DateTime<Utc>) -> Result<(), String> {
    let at = main_index(calendar).ok_or("That event cannot be read.")?;
    let start = calendar.children[at].get("DTSTART").and_then(ical::when).ok_or("That event has no start.")?;
    let main = &mut calendar.children[at];
    main.props.push(like_start("EXDATE", due, start, home));
    stamp(main, true);
    calendar.children.retain(|c| !is_event(c) || due_of(c, home) != Some(due));
    Ok(())
}

/// Removes the occurrence due at `due` and every one after it. Returns
/// false when that was all of them, and the event should be deleted.
pub fn remove_following(calendar: &mut Component, home: Tz, due: DateTime<Utc>) -> Result<bool, String> {
    Ok(end_before(calendar, home, due)? > 0)
}

// ----------------------------------------------------------- invitations

/// The address of an `ATTENDEE` or `ORGANIZER` line, lower-case, without
/// `mailto:`.
pub fn address(prop: &Prop) -> String {
    let v = unescape(&prop.value).trim().to_ascii_lowercase();
    v.strip_prefix("mailto:").unwrap_or(&v).trim().to_string()
}

fn partstat(prop: &Prop) -> String {
    prop.param("PARTSTAT").and_then(|p| p.values.first()).map_or_else(|| "needs-action".into(), |v| v.to_ascii_lowercase())
}

/// How the person with one of `mine` addresses answered an invitation to
/// this event: `needs-action`, `accepted`, `declined` or `tentative`.
/// `None` when they are not invited, or organise it themselves.
pub fn my_status(event: &Component, mine: &[String]) -> Option<String> {
    if event.get("ORGANIZER").is_some_and(|o| mine.contains(&address(o))) {
        return None;
    }
    event.all("ATTENDEE").find(|a| mine.contains(&address(a))).map(partstat)
}

/// Records an answer to an invitation on every copy of the event in the
/// calendar object. Returns false when none of `mine` is invited.
pub fn set_my_status(calendar: &mut Component, mine: &[String], answer: &str) -> Result<bool, String> {
    let value = match answer {
        "accepted" | "declined" | "tentative" => answer.to_ascii_uppercase(),
        _ => return Err("Answer yes, no or maybe.".into()),
    };
    let mut found = false;
    for event in calendar.children.iter_mut().filter(|c| is_event(c)) {
        let mut changed = false;
        for prop in event.props.iter_mut().filter(|p| p.name == "ATTENDEE" && mine.contains(&address(p))) {
            if partstat(prop) != answer {
                prop.params.retain(|x| x.name != "PARTSTAT" && x.name != "RSVP");
                prop.params.push(crate::vcard::Param { name: "PARTSTAT".into(), values: vec![value.clone()] });
                prop.touch();
                changed = true;
            }
            found = true;
        }
        if changed {
            stamp(event, false);
        }
    }
    Ok(found)
}

/// An event's notifications, as minutes before its start.
pub fn reminders(event: &Component) -> Vec<i64> {
    let mut out: Vec<i64> = event.children_named("VALARM").filter_map(reminder_minutes).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The plain text of a property for lists (title, place).
pub fn plain(event: &Component, name: &str) -> String {
    event.get(name).map(|p| unescape(&p.value)).unwrap_or_default().trim().to_string()
}

/// Turns a moment into the clock reading `home` shows for it.
pub fn local(at: DateTime<Utc>, home: Tz) -> String {
    home.from_utc_datetime(&at.naive_utc()).format(LOCAL).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NY: Tz = chrono_tz::America::New_York;

    const PHONE: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Phone//EN\r\nBEGIN:VEVENT\r\nUID:ev-1\r\nDTSTAMP:20260101T000000Z\r\n\
        DTSTART;TZID=America/New_York:20260302T100000\r\nDTEND;TZID=America/New_York:20260302T110000\r\nSUMMARY:Stand-up\r\n\
        LOCATION:Room 4\\, second floor\r\nRRULE:FREQ=WEEKLY;WKST=MO;BYDAY=MO,WE\r\nATTENDEE;CN=\"Lee, Sam\":mailto:sam@example.com\r\n\
        X-PHONE-ONLY;ODD=\"a;b\":keep me, exactly\r\nSTATUS:CONFIRMED\r\n\
        BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT10M\r\nDESCRIPTION:Soon\r\nEND:VALARM\r\n\
        BEGIN:VALARM\r\nACTION:EMAIL\r\nTRIGGER;VALUE=DATE-TIME:20260301T000000Z\r\nSUMMARY:x\r\nDESCRIPTION:y\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    fn at(text: &str) -> DateTime<Utc> {
        Utc.from_utc_datetime(&NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap())
    }

    fn starts(cal: &Component, from: &str, to: &str) -> Vec<String> {
        ical::occurrences(cal, at(from), at(to), NY).iter().map(|o| local(o.start, NY)[5..].to_string()).collect()
    }

    /// Lines of `text` that are not in `other`, ignoring the time stamps
    /// every edit refreshes.
    fn changed_lines(text: &str, other: &str) -> Vec<String> {
        text.lines().filter(|l| !other.lines().any(|o| o == *l)).filter(|l| !l.starts_with("DTSTAMP") && !l.starts_with("LAST-MODIFIED")).map(str::to_string).collect()
    }

    #[test]
    fn reads_the_form_from_an_event() {
        let cal = ical::parse(PHONE).unwrap();
        let v = view(&cal.children[0], chrono_tz::UTC);
        assert_eq!((v.title.as_str(), v.location.as_str()), ("Stand-up", "Room 4, second floor"));
        assert_eq!((v.start.as_str(), v.end.as_str(), v.timezone.as_str(), v.all_day), ("2026-03-02T10:00", "2026-03-02T11:00", "America/New_York", false));
        assert_eq!(v.reminders, vec![10], "the email alarm is not one the form shows");
        assert!(v.busy && v.status == "confirmed");
        let r = v.repeat.unwrap();
        assert_eq!((r.freq.as_str(), r.interval, r.days.clone(), r.ends.as_str(), r.custom), ("weekly", 1, vec!["MO".to_string(), "WE".into()], "never", false));

        // Whole days: the form's end is the last day, not the day after.
        let trip = ical::parse("BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:t\r\nDTSTART;VALUE=DATE:20260310\r\nDTEND;VALUE=DATE:20260313\r\nTRANSP:TRANSPARENT\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n").unwrap();
        let v = view(&trip.children[0], NY);
        assert_eq!((v.all_day, v.start.as_str(), v.end.as_str(), v.busy), (true, "2026-03-10", "2026-03-12", false));
        // Stored in UTC or without a zone: shown on the reader's clock.
        let utc = ical::parse("BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:u\r\nDTSTART:20260310T150000Z\r\nDURATION:PT90M\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n").unwrap();
        let v = view(&utc.children[0], NY);
        assert_eq!((v.start.as_str(), v.end.as_str(), v.timezone.as_str()), ("2026-03-10T11:00", "2026-03-10T12:30", "America/New_York"));
    }

    #[test]
    fn saving_an_unchanged_form_changes_nothing_but_the_time_stamps() {
        for home in [NY, chrono_tz::UTC, chrono_tz::Asia::Tokyo] {
            let mut cal = ical::parse(PHONE).unwrap();
            let v = view(&cal.children[0], home);
            edit_all(&mut cal, home, &v).unwrap();
            assert_eq!(changed_lines(&cal.to_text(), PHONE), Vec::<String>::new());
            assert_eq!(changed_lines(PHONE, &cal.to_text()), Vec::<String>::new());
        }
        // Also for an event stored in UTC and shown on another clock.
        let text = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:u\r\nDTSTAMP:20260101T000000Z\r\nDTSTART:20260310T150000Z\r\nDURATION:PT90M\r\nSUMMARY:x\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let mut cal = ical::parse(text).unwrap();
        let v = view(&cal.children[0], NY);
        edit_all(&mut cal, NY, &v).unwrap();
        assert_eq!(changed_lines(text, &cal.to_text()), Vec::<String>::new());
    }

    #[test]
    fn an_edit_touches_only_its_own_lines() {
        let mut cal = ical::parse(PHONE).unwrap();
        let mut v = view(&cal.children[0], NY);
        v.title = "Stand-up; new, room".into();
        v.reminders = vec![10, 60];
        edit_all(&mut cal, NY, &v).unwrap();
        let out = cal.to_text();
        assert_eq!(changed_lines(PHONE, &out), vec!["SUMMARY:Stand-up"]);
        let added = changed_lines(&out, PHONE);
        assert!(added.contains(&"SUMMARY:Stand-up\\; new\\, room".to_string()) && added.contains(&"TRIGGER:-PT60M".to_string()), "{added:?}");
        // What the form does not show is all still there.
        for kept in ["ATTENDEE;CN=\"Lee, Sam\":mailto:sam@example.com", "X-PHONE-ONLY;ODD=\"a;b\":keep me, exactly", "ACTION:EMAIL", "TRIGGER:-PT10M", "RRULE:FREQ=WEEKLY;WKST=MO;BYDAY=MO,WE"] {
            assert!(out.contains(kept), "lost {kept}");
        }
        assert!(!out.contains("SEQUENCE"), "nothing about the plan changed");
    }

    #[test]
    fn times_zones_and_whole_days_are_written_as_calendars_expect() {
        let mut cal = ical::parse(PHONE).unwrap();
        let mut v = view(&cal.children[0], NY);
        v.start = "2026-03-02T14:30".into();
        v.end = "2026-03-02T15:00".into();
        v.timezone = "Europe/Berlin".into();
        edit_all(&mut cal, NY, &v).unwrap();
        let out = cal.to_text();
        assert!(out.contains("DTSTART;TZID=Europe/Berlin:20260302T143000\r\n") && out.contains("DTEND;TZID=Europe/Berlin:20260302T150000\r\n"), "{out}");
        assert!(out.contains("SEQUENCE:1"));

        v.all_day = true;
        v.start = "2026-03-02".into();
        v.end = "2026-03-03".into();
        edit_all(&mut cal, NY, &v).unwrap();
        let out = cal.to_text();
        assert!(out.contains("DTSTART;VALUE=DATE:20260302\r\n") && out.contains("DTEND;VALUE=DATE:20260304\r\n") && out.contains("SEQUENCE:2"), "{out}");

        v.end = "2026-03-01".into();
        assert!(edit_all(&mut cal, NY, &v).unwrap_err().contains("before it starts"));
        v.all_day = false;
        v.start = "2026-03-02T10:00".into();
        v.end = "2026-03-02T11:00".into();
        v.timezone = "Mars/Olympus".into();
        assert!(edit_all(&mut cal, NY, &v).unwrap_err().contains("time zone"));
    }

    #[test]
    fn repeat_rules_round_trip_and_odd_ones_are_left_alone() {
        let simple = |rule: &str| {
            let r = read_repeat(rule);
            assert!(!r.custom, "{rule}");
            write_repeat(&r, false, true).unwrap()
        };
        assert_eq!(simple("FREQ=DAILY"), "FREQ=DAILY");
        assert_eq!(simple("FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,TH;WKST=SU"), "FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,TH");
        assert_eq!(simple("FREQ=MONTHLY;BYDAY=2TU;COUNT=6"), "FREQ=MONTHLY;BYDAY=2TU;COUNT=6");
        assert_eq!(simple("FREQ=MONTHLY;BYDAY=-1FR"), "FREQ=MONTHLY;BYDAY=-1FR");
        assert_eq!(simple("FREQ=YEARLY;UNTIL=20301231T000000Z"), "FREQ=YEARLY;UNTIL=20301231T235959Z");
        assert_eq!(write_repeat(&read_repeat("FREQ=YEARLY;UNTIL=20301231"), true, false).unwrap(), "FREQ=YEARLY;UNTIL=20301231");
        for odd in ["FREQ=MONTHLY;BYSETPOS=-1;BYDAY=MO,TU,WE,TH,FR", "FREQ=HOURLY", "FREQ=YEARLY;BYMONTH=1,7", "FREQ=DAILY;BYDAY=MO"] {
            assert!(read_repeat(odd).custom, "{odd}");
        }
        // An odd rule shown and saved untouched stays exactly as it was.
        let text = PHONE.replace("RRULE:FREQ=WEEKLY;WKST=MO;BYDAY=MO,WE", "RRULE:FREQ=MONTHLY;BYSETPOS=-1;BYDAY=MO,TU,WE,TH,FR");
        let mut cal = ical::parse(&text).unwrap();
        let mut v = view(&cal.children[0], NY);
        v.title = "Renamed".into();
        edit_all(&mut cal, NY, &v).unwrap();
        assert!(cal.to_text().contains("RRULE:FREQ=MONTHLY;BYSETPOS=-1;BYDAY=MO,TU,WE,TH,FR\r\n"));
        // Chosen away from, it is replaced; chosen "does not repeat", removed.
        v.repeat = Some(Repeat { freq: "daily".into(), interval: 1, ends: "count".into(), count: 3, ..Repeat::default() });
        edit_all(&mut cal, NY, &v).unwrap();
        assert!(cal.to_text().contains("RRULE:FREQ=DAILY;COUNT=3\r\n"));
        v.repeat = None;
        edit_all(&mut cal, NY, &v).unwrap();
        assert!(!cal.to_text().contains("RRULE"));
    }

    #[test]
    fn one_occurrence_can_be_changed_or_removed() {
        let mut cal = ical::parse(PHONE).unwrap();
        assert_eq!(starts(&cal, "2026-03-01 00:00", "2026-03-12 00:00"), vec!["03-02T10:00", "03-04T10:00", "03-09T10:00", "03-11T10:00"]);
        // Wednesday the 4th moves to the afternoon.
        let due = at("2026-03-04 15:00");
        let mut v = view_at(&cal, NY, Some(due)).unwrap();
        assert_eq!(v.start, "2026-03-04T10:00");
        v.start = "2026-03-04T16:00".into();
        v.end = "2026-03-04T17:00".into();
        v.title = "Stand-up (late)".into();
        edit_one(&mut cal, NY, due, &v).unwrap();
        assert_eq!(starts(&cal, "2026-03-01 00:00", "2026-03-12 00:00"), vec!["03-02T10:00", "03-04T16:00", "03-09T10:00", "03-11T10:00"]);
        let out = cal.to_text();
        assert!(out.contains("RECURRENCE-ID;TZID=America/New_York:20260304T100000\r\n") && out.matches("RRULE").count() == 1, "{out}");
        assert_eq!(ical::facts(&cal).unwrap().uid, "ev-1", "still one event to sync clients");
        // Changing it again edits the copy; no second copy appears.
        let mut again = view_at(&cal, NY, Some(due)).unwrap();
        assert_eq!((again.title.as_str(), again.start.as_str()), ("Stand-up (late)", "2026-03-04T16:00"));
        again.location = "Online".into();
        edit_one(&mut cal, NY, due, &again).unwrap();
        assert_eq!(cal.children.iter().filter(|c| c.name == "VEVENT").count(), 2);

        // Monday the 9th is cancelled; removing the changed Wednesday too.
        remove_one(&mut cal, NY, at("2026-03-09 14:00")).unwrap();
        remove_one(&mut cal, NY, due).unwrap();
        assert_eq!(starts(&cal, "2026-03-01 00:00", "2026-03-12 00:00"), vec!["03-02T10:00", "03-11T10:00"]);
        assert!(cal.to_text().contains("EXDATE;TZID=America/New_York:20260309T100000\r\n"));
        assert_eq!(cal.children.iter().filter(|c| c.name == "VEVENT").count(), 1);
    }

    #[test]
    fn moving_the_whole_series_keeps_its_exceptions_on_their_occurrences() {
        let mut cal = ical::parse(PHONE).unwrap();
        remove_one(&mut cal, NY, at("2026-03-09 14:00")).unwrap();
        let due = at("2026-03-04 15:00");
        let mut one = view_at(&cal, NY, Some(due)).unwrap();
        one.title = "Changed".into();
        edit_one(&mut cal, NY, due, &one).unwrap();
        // The whole series moves an hour later.
        let mut v = view_at(&cal, NY, None).unwrap();
        v.start = "2026-03-02T11:00".into();
        v.end = "2026-03-02T12:00".into();
        edit_all(&mut cal, NY, &v).unwrap();
        let found = ical::occurrences(&cal, at("2026-03-01 00:00"), at("2026-03-12 00:00"), NY);
        let shown: Vec<(String, usize)> = found.iter().map(|o| (local(o.start, NY)[5..].to_string(), o.component)).collect();
        // The 9th is still skipped and the 4th is still the changed copy
        // (which keeps the time it was given).
        assert_eq!(shown, vec![("03-02T11:00".to_string(), 0), ("03-04T10:00".to_string(), 1), ("03-11T11:00".to_string(), 0)]);
    }

    #[test]
    fn this_and_following_ends_one_series_and_starts_another() {
        let text = PHONE.replace("RRULE:FREQ=WEEKLY;WKST=MO;BYDAY=MO,WE", "RRULE:FREQ=WEEKLY;COUNT=6");
        let mut cal = ical::parse(&text).unwrap();
        let due = at("2026-03-16 14:00"); // the third of six Mondays
        let mut v = view_at(&cal, NY, Some(due)).unwrap();
        v.title = "Stand-up, new time".into();
        v.start = "2026-03-16T09:00".into();
        v.end = "2026-03-16T09:30".into();
        let next = split_at(&mut cal, NY, due, &v).unwrap();
        assert_eq!(starts(&cal, "2026-03-01 00:00", "2026-06-01 00:00"), vec!["03-02T10:00", "03-09T10:00"]);
        assert_eq!(starts(&next, "2026-03-01 00:00", "2026-06-01 00:00"), vec!["03-16T09:00", "03-23T09:00", "03-30T09:00", "04-06T09:00"]);
        let (old, new) = (ical::facts(&cal).unwrap(), ical::facts(&next).unwrap());
        assert!(old.uid == "ev-1" && new.uid != "ev-1" && new.summary == "Stand-up, new time");
        assert!(next.to_text().contains("X-PHONE-ONLY;ODD=\"a;b\":keep me, exactly"), "the new series keeps what the form does not show");

        // Removing from an occurrence on: the rest goes, the start stays.
        assert!(remove_following(&mut cal, NY, at("2026-03-09 14:00")).unwrap());
        assert_eq!(starts(&cal, "2026-03-01 00:00", "2026-06-01 00:00"), vec!["03-02T10:00"]);
        // From the very first one on, nothing is left.
        assert!(!remove_following(&mut cal, NY, at("2026-03-02 15:00")).unwrap());
    }

    #[test]
    fn an_event_has_its_own_colour() {
        let mut cal = ical::parse(PHONE).unwrap();
        let mut v = view(&cal.children[0], NY);
        assert_eq!(v.color, "");
        v.color = "tomato".into();
        edit_all(&mut cal, NY, &v).unwrap();
        assert!(cal.to_text().contains("\r\nCOLOR:tomato\r\n"));
        assert_eq!(view(&cal.children[0], NY).color, "tomato");
        v.color = "red; x".into();
        assert!(edit_all(&mut cal, NY, &v).unwrap_err().contains("colour"));
        v.color = String::new();
        edit_all(&mut cal, NY, &v).unwrap();
        assert!(!cal.to_text().contains("COLOR"), "back to the calendar's colour");
    }

    #[test]
    fn answers_an_invitation() {
        let text = PHONE.replace("ATTENDEE;CN=\"Lee, Sam\":mailto:sam@example.com", "ORGANIZER;CN=Boss:mailto:boss@example.com\r\nATTENDEE;CN=\"Lee, Sam\";RSVP=TRUE:mailto:Sam@Example.com");
        let mut cal = ical::parse(&text).unwrap();
        let me = vec!["sam@example.com".to_string()];
        assert_eq!(my_status(&cal.children[0], &me).as_deref(), Some("needs-action"));
        assert_eq!(my_status(&cal.children[0], &["boss@example.com".to_string()]), None, "the organiser is not asked");
        assert!(set_my_status(&mut cal, &me, "accepted").unwrap());
        assert_eq!(my_status(&cal.children[0], &me).as_deref(), Some("accepted"));
        assert!(cal.to_text().contains("ATTENDEE;CN=\"Lee, Sam\";PARTSTAT=ACCEPTED:mailto:Sam@Example.com"), "{}", cal.to_text());
        assert!(!set_my_status(&mut cal, &["nobody@example.com".to_string()], "declined").unwrap());
        assert!(set_my_status(&mut cal, &me, "sometimes").is_err());
    }

    #[test]
    fn guests_are_added_and_removed_keeping_their_answers() {
        let mut cal = ical::parse(PHONE).unwrap();
        let mut v = view(&cal.children[0], NY);
        assert_eq!(v.guests, vec![Guest { email: "sam@example.com".into(), name: "Lee, Sam".into(), status: "needs-action".into() }]);
        set_my_status(&mut cal, &["sam@example.com".to_string()], "accepted").unwrap();
        v.guests.push(Guest { email: "Kim@Example.com".into(), name: "Kim".into(), ..Guest::default() });
        edit_all(&mut cal, NY, &v).unwrap();
        let out = cal.to_text().replace("\r\n ", "");
        assert!(out.contains("PARTSTAT=ACCEPTED:mailto:sam@example.com") && out.contains("ATTENDEE;CN=Kim;ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:kim@example.com"), "{out}");
        let mut v = view(&cal.children[0], NY);
        v.guests.retain(|g| g.email != "sam@example.com");
        edit_all(&mut cal, NY, &v).unwrap();
        assert!(!cal.to_text().contains("sam@example.com") && cal.to_text().contains("kim@example.com"));
        v.guests.push(Guest { email: "not an address".into(), ..Guest::default() });
        assert!(edit_all(&mut cal, NY, &v).unwrap_err().contains("not an email address"));
    }

    #[test]
    fn creates_an_event() {
        let form = View {
            title: "Dentist".into(),
            start: "2026-04-01T09:00".into(),
            end: "2026-04-01T09:45".into(),
            timezone: "America/New_York".into(),
            reminders: vec![30],
            busy: true,
            status: "confirmed".into(),
            repeat: Some(Repeat { freq: "monthly".into(), interval: 6, ends: "never".into(), ..Repeat::default() }),
            ..View::default()
        };
        let cal = create(&form, NY).unwrap();
        let facts = ical::facts(&ical::parse(&cal.to_text()).unwrap()).unwrap();
        assert!(facts.summary == "Dentist" && facts.repeats && !facts.uid.is_empty());
        // Read back, it is the form that made it.
        let back = view(&cal.children[0], NY);
        assert_eq!(View { repeat: None, ..back.clone() }, View { repeat: None, ..form.clone() });
        assert_eq!(back.repeat.map(|r| (r.freq, r.interval, r.custom)), Some(("monthly".to_string(), 6, false)));
        assert!(cal.to_text().contains("RRULE:FREQ=MONTHLY;INTERVAL=6\r\n") && cal.to_text().contains("TRIGGER:-PT30M\r\n"));
        assert!(create(&View { start: "soon".into(), ..View::default() }, NY).is_err());
    }
}
