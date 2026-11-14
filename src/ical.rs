//! iCalendar text (RFC 5545): calendar events as sync clients send them.
//!
//! The same rule as for contacts keeps events from degrading: an event is
//! stored exactly as it arrived, and a property nobody changed is written
//! back with the bytes it came with (`vcard::Prop` carries them; the line
//! format of the two standards is the same).
//!
//! What this module adds is the nesting (`VCALENDAR` → `VEVENT` → `VALARM`)
//! and time: when an event starts and ends, in which zone, and where its
//! repetitions fall.

use chrono::{DateTime, Duration, LocalResult, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;

use crate::vcard::{self, ParseError, Prop, unescape};

/// More repetitions than this are not worked out for one event in one
/// request; a rule that asks for more is treated as going on for ever.
const MAX_REPEATS: u16 = 5000;

#[derive(Debug, Clone, Default)]
pub struct Component {
    /// Upper-case, e.g. `VEVENT`.
    pub name: String,
    pub props: Vec<Prop>,
    pub children: Vec<Component>,
}

impl Component {
    pub fn get(&self, name: &str) -> Option<&Prop> {
        self.props.iter().find(|p| p.name == name)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Prop> + 'a {
        self.props.iter().filter(move |p| p.name == name)
    }

    /// The first property's value as plain text.
    pub fn text(&self, name: &str) -> String {
        self.get(name).map(|p| unescape(&p.value)).unwrap_or_default()
    }

    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Component> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    fn write(&self, out: &mut String) {
        out.push_str("BEGIN:");
        out.push_str(&self.name);
        out.push_str("\r\n");
        for p in &self.props {
            p.write(out);
        }
        for c in &self.children {
            c.write(out);
        }
        out.push_str("END:");
        out.push_str(&self.name);
        out.push_str("\r\n");
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }
}

/// Parses text holding exactly one `VCALENDAR`.
pub fn parse(text: &str) -> Result<Component, ParseError> {
    let mut stack: Vec<Component> = Vec::new();
    let mut root = None;
    for prop in vcard::content_lines(text)? {
        let bare = prop.group.is_none();
        if bare && prop.name == "BEGIN" {
            if root.is_some() {
                return Err(ParseError("expected one calendar, found more".into()));
            }
            if stack.len() >= 8 {
                return Err(ParseError("components are nested too deeply".into()));
            }
            stack.push(Component { name: prop.value.trim().to_ascii_uppercase(), ..Component::default() });
        } else if bare && prop.name == "END" {
            let done = stack.pop().ok_or_else(|| ParseError("END without BEGIN".into()))?;
            if !done.name.eq_ignore_ascii_case(prop.value.trim()) {
                return Err(ParseError(format!("END:{} closes BEGIN:{}", prop.value.trim(), done.name)));
            }
            match stack.last_mut() {
                Some(parent) => parent.children.push(done),
                None => root = Some(done),
            }
        } else {
            match stack.last_mut() {
                Some(top) => top.props.push(prop),
                None => return Err(ParseError("text outside the calendar".into())),
            }
        }
    }
    if !stack.is_empty() {
        return Err(ParseError("the calendar is missing its END".into()));
    }
    match root {
        Some(c) if c.name == "VCALENDAR" => Ok(c),
        Some(c) => Err(ParseError(format!("expected a VCALENDAR, found {}", c.name))),
        None => Err(ParseError("no calendar found".into())),
    }
}

// ------------------------------------------------------------------ time

/// A point in time the way iCalendar writes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// A whole day, wherever the reader is (`VALUE=DATE`).
    Date(NaiveDate),
    /// A clock time wherever the reader is: no zone given.
    Floating(NaiveDateTime),
    Utc(DateTime<Utc>),
    Zoned(NaiveDateTime, Tz),
}

/// The moment a local clock time means in `tz`. A time that does not exist
/// (the hour skipped in spring) is taken an hour later, one that happens
/// twice (in autumn) the first time.
fn local_in(naive: NaiveDateTime, tz: Tz) -> DateTime<Utc> {
    match tz.from_local_datetime(&naive) {
        LocalResult::Single(t) | LocalResult::Ambiguous(t, _) => t.with_timezone(&Utc),
        LocalResult::None => tz
            .from_local_datetime(&(naive + Duration::hours(1)))
            .earliest()
            .map_or_else(|| Utc.from_utc_datetime(&naive), |t| t.with_timezone(&Utc)),
    }
}

impl When {
    pub fn is_date(self) -> bool {
        matches!(self, Self::Date(_))
    }

    /// The moment this is, reading zone-less times as being in `home`.
    pub fn utc(self, home: Tz) -> DateTime<Utc> {
        match self {
            Self::Date(d) => local_in(d.and_time(chrono::NaiveTime::MIN), home),
            Self::Floating(n) => local_in(n, home),
            Self::Utc(t) => t,
            Self::Zoned(n, tz) => local_in(n, tz),
        }
    }

    /// The zone the clock reading is in.
    fn zone(self, home: Tz) -> Tz {
        match self {
            Self::Zoned(_, tz) => tz,
            Self::Utc(_) => chrono_tz::UTC,
            Self::Date(_) | Self::Floating(_) => home,
        }
    }
}

/// Reads one date or date-time value (`20260314`, `20260314T090000`,
/// `20260314T090000Z`), in the zone a `TZID` names if it is a known one.
/// An unknown zone name reads as a floating time: wrong by the offset at
/// worst, which is better than losing the event.
fn parse_value(value: &str, tzid: Option<&str>) -> Option<When> {
    let v = value.trim();
    if v.len() == 8 {
        return NaiveDate::parse_from_str(v, "%Y%m%d").ok().map(When::Date);
    }
    let (body, utc) = match v.strip_suffix(['Z', 'z']) {
        Some(b) => (b, true),
        None => (v, false),
    };
    let naive = NaiveDateTime::parse_from_str(body, "%Y%m%dT%H%M%S").ok()?;
    if utc {
        return Some(When::Utc(Utc.from_utc_datetime(&naive)));
    }
    match tzid.and_then(|z| z.trim().trim_start_matches('/').parse::<Tz>().ok()) {
        Some(tz) => Some(When::Zoned(naive, tz)),
        None => Some(When::Floating(naive)),
    }
}

pub fn when(prop: &Prop) -> Option<When> {
    let tzid = prop.param("TZID").and_then(|p| p.values.first()).map(String::as_str);
    parse_value(&prop.value, tzid)
}

/// Every value of a property that may list several (`EXDATE`, `RDATE`).
pub fn whens(prop: &Prop) -> Vec<When> {
    let tzid = prop.param("TZID").and_then(|p| p.values.first()).map(String::as_str);
    // An RDATE may also hold periods (`start/end`); only the start matters.
    prop.value.split(',').filter_map(|v| parse_value(v.split('/').next().unwrap_or(v), tzid)).collect()
}

/// `P1DT2H30M`, `PT45M`, `P2W`, optionally signed.
pub fn parse_duration(text: &str) -> Option<Duration> {
    let t = text.trim();
    let (negative, t) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let t = t.strip_prefix(['P', 'p'])?;
    let mut total = Duration::zero();
    let mut number = String::new();
    let mut in_time = false;
    let mut any = false;
    for c in t.chars() {
        match c.to_ascii_uppercase() {
            'T' => in_time = true,
            d if d.is_ascii_digit() => number.push(d),
            unit => {
                let n: i64 = number.parse().ok()?;
                number.clear();
                total += match (unit, in_time) {
                    ('W', false) => Duration::try_weeks(n)?,
                    ('D', false) => Duration::try_days(n)?,
                    ('H', true) => Duration::try_hours(n)?,
                    ('M', true) => Duration::try_minutes(n)?,
                    ('S', true) => Duration::try_seconds(n)?,
                    _ => return None,
                };
                any = true;
            }
        }
    }
    (any && number.is_empty()).then_some(if negative { -total } else { total })
}

// --------------------------------------------------------------- events

/// One appearance of an event on the calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub all_day: bool,
    /// Index into the calendar's children of the `VEVENT` that describes
    /// it: the event itself, or the changed copy of one repetition.
    pub component: usize,
    /// For one of a series: when this repetition was originally due.
    pub recurrence: Option<DateTime<Utc>>,
}

/// How long an event lasts: `DTEND` − `DTSTART`, or `DURATION`, or (as the
/// standard says) one day for a whole-day event and no time for another.
fn length(event: &Component, start: When, home: Tz) -> Duration {
    if let Some(end) = event.get("DTEND").and_then(when) {
        let span = end.utc(home) - start.utc(home);
        if span >= Duration::zero() {
            return span;
        }
    }
    if let Some(d) = event.get("DURATION").and_then(|p| parse_duration(&p.value)).filter(|d| *d >= Duration::zero()) {
        return d;
    }
    if start.is_date() { Duration::days(1) } else { Duration::zero() }
}

/// The repetitions of `event` as the recurrence library understands them,
/// or `None` when it does not repeat or its rule cannot be read.
fn rule_set(event: &Component, start: When, home: Tz) -> Option<rrule::RRuleSet> {
    let zone = start.zone(home);
    let dt_start = zone.from_utc_datetime(&start.utc(home).naive_utc()).with_timezone(&rrule::Tz::Tz(zone));
    let in_zone = |w: When| w.utc(home).with_timezone(&rrule::Tz::Tz(zone));
    let mut set = rrule::RRuleSet::new(dt_start);
    let mut repeats = false;
    for rule in event.all("RRULE") {
        let parsed = read_rule(&rule.value, dt_start, start.is_date() || matches!(start, When::Floating(_)))?;
        set = set.rrule(parsed);
        repeats = true;
    }
    for extra in event.all("RDATE").flat_map(whens) {
        set = set.rdate(in_zone(extra));
        repeats = true;
    }
    if !repeats {
        return None;
    }
    for skipped in event.all("EXDATE").flat_map(whens) {
        set = set.exdate(in_zone(skipped));
    }
    Some(set)
}

/// Reads an `RRULE`. Apps write `UNTIL` in ways the standard does not allow
/// (a bare date, or a local time, on a rule whose start has a zone); those
/// are read as the end of that day, or that time in UTC, rather than
/// refused.
fn read_rule(text: &str, dt_start: DateTime<rrule::Tz>, zoneless: bool) -> Option<rrule::RRule> {
    let attempt = |t: &str| t.parse::<rrule::RRule<rrule::Unvalidated>>().ok()?.validate(dt_start).ok();
    if let Some(rule) = attempt(text) {
        return Some(rule);
    }
    let fixed: Vec<String> = text
        .split(';')
        .map(|part| match part.split_once('=') {
            Some((k, v)) if k.eq_ignore_ascii_case("UNTIL") => {
                let v = v.trim();
                let v = if v.len() == 8 { format!("{v}T235959") } else { v.trim_end_matches(['Z', 'z']).to_string() };
                format!("UNTIL={v}{}", if zoneless { "" } else { "Z" })
            }
            _ => part.to_string(),
        })
        .collect();
    attempt(&fixed.join(";")).or_else(|| {
        // The other way round: a zone-less start with a UTC limit.
        let flipped: Vec<String> = fixed.iter().map(|p| if p.starts_with("UNTIL=") && zoneless { format!("{p}Z") } else { p.clone() }).collect();
        attempt(&flipped.join(";"))
    })
}

fn events(calendar: &Component) -> impl Iterator<Item = (usize, &Component)> {
    calendar.children.iter().enumerate().filter(|(_, c)| c.name == "VEVENT")
}

/// Where the calendar object's events fall between `from` and `to`. A
/// changed repetition replaces the one the rule would have given; one
/// moved out of the window is left out, one moved into it is included.
pub fn occurrences(calendar: &Component, from: DateTime<Utc>, to: DateTime<Utc>, home: Tz) -> Vec<Occurrence> {
    let overlaps = |start: DateTime<Utc>, end: DateTime<Utc>| start < to && (end > from || (end == start && start >= from));
    let mut out = Vec::new();
    // Changed repetitions, by the moment they were originally due.
    let changed: Vec<(usize, DateTime<Utc>)> = events(calendar)
        .filter_map(|(i, e)| Some((i, e.get("RECURRENCE-ID").and_then(when)?.utc(home))))
        .collect();
    for (i, event) in events(calendar) {
        let Some(start) = event.get("DTSTART").and_then(when) else { continue };
        let span = length(event, start, home);
        let all_day = start.is_date();
        if let Some((_, due)) = changed.iter().find(|(c, _)| *c == i) {
            let begins = start.utc(home);
            if overlaps(begins, begins + span) {
                out.push(Occurrence { start: begins, end: begins + span, all_day, component: i, recurrence: Some(*due) });
            }
            continue;
        }
        let Some(set) = rule_set(event, start, home) else {
            let begins = start.utc(home);
            if overlaps(begins, begins + span) {
                out.push(Occurrence { start: begins, end: begins + span, all_day, component: i, recurrence: None });
            }
            continue;
        };
        let zone = rrule::Tz::Tz(start.zone(home));
        // One that began before the window may still reach into it.
        let window = set.after((from - span - Duration::seconds(1)).with_timezone(&zone)).before(to.with_timezone(&zone));
        for at in window.all(MAX_REPEATS).dates {
            let begins = at.with_timezone(&Utc);
            if changed.iter().any(|(_, due)| *due == begins) || !overlaps(begins, begins + span) {
                continue;
            }
            out.push(Occurrence { start: begins, end: begins + span, all_day, component: i, recurrence: Some(begins) });
        }
    }
    out.sort_by_key(|o| (o.start, o.component));
    out
}

/// What the database keeps beside an event's text, for lists and for
/// finding the events of a period without reading every one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    pub uid: String,
    pub summary: String,
    /// Seconds since 1970 of the earliest start.
    pub first: i64,
    /// Seconds since 1970 of the latest end; `i64::MAX` for a series
    /// without an end.
    pub last: i64,
    pub all_day: bool,
    pub repeats: bool,
}

/// How far zone-less times can be from UTC either way; the stored range is
/// widened by it so that no reader's zone can put an event outside it.
const ZONE_SLACK: i64 = 14 * 3600;

/// Checks that `calendar` is something a calendar collection may hold (one
/// event, with its changed repetitions) and works out its `Facts`.
pub fn facts(calendar: &Component) -> Result<Facts, String> {
    if let Some(other) = calendar.children.iter().find(|c| matches!(c.name.as_str(), "VTODO" | "VJOURNAL" | "VFREEBUSY")) {
        return Err(format!("only events are stored here, not {}", other.name));
    }
    let all: Vec<&Component> = events(calendar).map(|(_, e)| e).collect();
    let Some(main) = all.iter().find(|e| e.get("RECURRENCE-ID").is_none()).or(all.first()) else {
        return Err("the calendar holds no event".into());
    };
    let uid = main.text("UID").trim().to_string();
    if uid.is_empty() {
        return Err("the event has no UID".into());
    }
    if all.iter().any(|e| e.text("UID").trim() != uid) {
        return Err("one calendar object holds one event; these have different UIDs".into());
    }
    let home = chrono_tz::UTC;
    let mut first = i64::MAX;
    let mut last = i64::MIN;
    let mut zoneless = false;
    let mut repeats = false;
    for event in &all {
        let Some(start) = event.get("DTSTART").and_then(when) else {
            return Err("the event has no readable start (DTSTART)".into());
        };
        zoneless |= matches!(start, When::Date(_) | When::Floating(_));
        let span = length(event, start, home);
        let begins = start.utc(home);
        first = first.min(begins.timestamp());
        last = last.max((begins + span).timestamp());
        if event.get("RECURRENCE-ID").is_some() {
            continue;
        }
        let has_rule = event.get("RRULE").is_some() || event.get("RDATE").is_some();
        repeats |= has_rule;
        if !has_rule {
            continue;
        }
        let endless = event.all("RRULE").any(|r| {
            let upper = r.value.to_ascii_uppercase();
            !upper.contains("COUNT=") && !upper.contains("UNTIL=")
        });
        match rule_set(event, start, home) {
            // A rule that cannot be read: the event is kept and shown at
            // its first date, and never assumed to have ended.
            None => last = i64::MAX,
            Some(_) if endless => last = i64::MAX,
            Some(set) => {
                let result = set.all(MAX_REPEATS);
                match result.dates.last() {
                    Some(end) if !result.limited => last = last.max((end.with_timezone(&Utc) + span).timestamp()),
                    _ => last = i64::MAX,
                }
            }
        }
    }
    if zoneless {
        first = first.saturating_sub(ZONE_SLACK);
        last = last.saturating_add(ZONE_SLACK);
    }
    Ok(Facts { uid, summary: main.text("SUMMARY").trim().to_string(), first, last, all_day: main.get("DTSTART").and_then(when).is_some_and(When::is_date), repeats })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(lines: &str) -> String {
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\n{lines}END:VCALENDAR\r\n")
    }

    fn at(text: &str) -> DateTime<Utc> {
        Utc.from_utc_datetime(&NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap())
    }

    fn starts(cal: &Component, from: &str, to: &str, home: Tz) -> Vec<String> {
        occurrences(cal, at(from), at(to), home).iter().map(|o| o.start.format("%m-%d %H:%M").to_string()).collect()
    }

    const MEETING: &str = "BEGIN:VEVENT\r\nUID:meet-1\r\nDTSTAMP:20260101T000000Z\r\nDTSTART;TZID=Europe/Berlin:20260302T100000\r\n\
        DTEND;TZID=Europe/Berlin:20260302T110000\r\nSUMMARY:Stand-up\\, weekly\r\nRRULE:FREQ=WEEKLY;COUNT=5\r\n\
        EXDATE;TZID=Europe/Berlin:20260316T100000\r\nX-ODD;P=\"a;b\":kept as it is\r\n\
        BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT10M\r\nDESCRIPTION:Soon\r\nEND:VALARM\r\nEND:VEVENT\r\n";

    #[test]
    fn untouched_calendar_round_trips_byte_for_byte() {
        let text = event(MEETING);
        let cal = parse(&text).unwrap();
        assert_eq!(cal.to_text(), text);
        let ev = &cal.children[0];
        assert_eq!((ev.name.as_str(), ev.text("SUMMARY").as_str(), ev.children[0].name.as_str()), ("VEVENT", "Stand-up, weekly", "VALARM"));
    }

    #[test]
    fn rejects_what_is_not_one_calendar() {
        for bad in [
            "",
            "BEGIN:VEVENT\r\nUID:x\r\nEND:VEVENT\r\n",
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nEND:VCALENDAR\r\n",
            "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nEND:VTODO\r\nEND:VCALENDAR\r\n",
            "BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\nBEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n",
            "junk\r\nBEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n",
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        assert!(facts(&parse(&event("")).unwrap()).is_err(), "no event");
        assert!(facts(&parse(&event("BEGIN:VTODO\r\nUID:t\r\nEND:VTODO\r\n")).unwrap()).unwrap_err().contains("VTODO"));
        assert!(facts(&parse(&event("BEGIN:VEVENT\r\nDTSTART:20260101T000000Z\r\nEND:VEVENT\r\n")).unwrap()).unwrap_err().contains("UID"));
        assert!(facts(&parse(&event("BEGIN:VEVENT\r\nUID:a\r\nEND:VEVENT\r\n")).unwrap()).unwrap_err().contains("DTSTART"));
        let two = event("BEGIN:VEVENT\r\nUID:a\r\nDTSTART:20260101T000000Z\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:b\r\nDTSTART:20260101T000000Z\r\nEND:VEVENT\r\n");
        assert!(facts(&parse(&two).unwrap()).unwrap_err().contains("different UIDs"));
    }

    #[test]
    fn reads_times_in_their_zones() {
        let p = |line: &str| when(&vcard::content_lines(line).unwrap()[0]).unwrap();
        assert_eq!(p("DTSTART:20260314T090000Z").utc(chrono_tz::UTC), at("2026-03-14 09:00"));
        assert_eq!(p("DTSTART;TZID=America/New_York:20260314T090000").utc(chrono_tz::UTC), at("2026-03-14 13:00"));
        // Zone-less and whole-day values are read where the reader is.
        assert_eq!(p("DTSTART:20260314T090000").utc(chrono_tz::Europe::Berlin), at("2026-03-14 08:00"));
        assert!(p("DTSTART;VALUE=DATE:20260314").is_date());
        assert_eq!(p("DTSTART;VALUE=DATE:20260314").utc(chrono_tz::Asia::Tokyo), at("2026-03-13 15:00"));
        // An unknown zone name does not lose the event.
        assert_eq!(p("DTSTART;TZID=Mars/Olympus:20260314T090000"), When::Floating(at("2026-03-14 09:00").naive_utc()));
        // The hour that does not exist when clocks go forward.
        assert_eq!(p("DTSTART;TZID=Europe/Berlin:20260329T023000").utc(chrono_tz::UTC), at("2026-03-29 01:30"));
    }

    #[test]
    fn reads_durations() {
        assert_eq!(parse_duration("PT45M"), Some(Duration::minutes(45)));
        assert_eq!(parse_duration("P1DT2H30M"), Some(Duration::minutes(26 * 60 + 30)));
        assert_eq!(parse_duration("-P2W"), Some(Duration::weeks(-2)));
        assert_eq!((parse_duration("P"), parse_duration("PT"), parse_duration("1H"), parse_duration("P1H")), (None, None, None, None));
    }

    #[test]
    fn a_series_repeats_skips_and_keeps_its_local_time() {
        let cal = parse(&event(MEETING)).unwrap();
        // Weekly at 10:00 in Berlin: 09:00 UTC in winter, 08:00 once summer
        // time starts on 29 March. The 16th is skipped.
        assert_eq!(starts(&cal, "2026-03-01 00:00", "2026-05-01 00:00", chrono_tz::UTC), vec!["03-02 09:00", "03-09 09:00", "03-23 09:00", "03-30 08:00"]);
        // Only what overlaps the window; one in progress at its start counts.
        assert_eq!(starts(&cal, "2026-03-09 09:30", "2026-03-23 09:00", chrono_tz::UTC), vec!["03-09 09:00"]);
        let f = facts(&cal).unwrap();
        assert_eq!((f.uid.as_str(), f.summary.as_str(), f.repeats, f.all_day), ("meet-1", "Stand-up, weekly", true, false));
        assert_eq!((f.first, f.last), (at("2026-03-02 09:00").timestamp(), at("2026-03-30 09:00").timestamp()));
    }

    #[test]
    fn a_changed_repetition_replaces_the_original() {
        let moved = "BEGIN:VEVENT\r\nUID:meet-1\r\nRECURRENCE-ID;TZID=Europe/Berlin:20260309T100000\r\n\
            DTSTART;TZID=Europe/Berlin:20260310T150000\r\nDTEND;TZID=Europe/Berlin:20260310T160000\r\nSUMMARY:Moved\r\nEND:VEVENT\r\n";
        let cal = parse(&event(&format!("{MEETING}{moved}"))).unwrap();
        let found = occurrences(&cal, at("2026-03-01 00:00"), at("2026-03-20 00:00"), chrono_tz::UTC);
        let shown: Vec<(String, usize)> = found.iter().map(|o| (o.start.format("%m-%d %H:%M").to_string(), o.component)).collect();
        assert_eq!(shown, vec![("03-02 09:00".to_string(), 0), ("03-10 14:00".to_string(), 1)]);
        assert_eq!(found[1].recurrence, Some(at("2026-03-09 09:00")));
        assert_eq!(facts(&cal).unwrap().uid, "meet-1");
    }

    #[test]
    fn whole_days_endless_series_and_odd_rules() {
        let birthday = parse(&event("BEGIN:VEVENT\r\nUID:b\r\nDTSTART;VALUE=DATE:20200229\r\nSUMMARY:Leap\r\nRRULE:FREQ=YEARLY\r\nEND:VEVENT\r\n")).unwrap();
        let f = facts(&birthday).unwrap();
        assert!(f.all_day && f.repeats && f.last == i64::MAX);
        assert_eq!(starts(&birthday, "2023-01-01 00:00", "2029-01-01 00:00", chrono_tz::UTC), vec!["02-29 00:00", "02-29 00:00"]);
        let day = occurrences(&birthday, at("2024-02-29 12:00"), at("2024-02-29 13:00"), chrono_tz::UTC);
        assert_eq!(day[0].end - day[0].start, Duration::days(1));

        // UNTIL as a bare date on a timed series: commonly written, not allowed, still read.
        let odd = parse(&event("BEGIN:VEVENT\r\nUID:o\r\nDTSTART;TZID=Europe/Berlin:20260105T080000\r\nDURATION:PT30M\r\nRRULE:FREQ=DAILY;UNTIL=20260107\r\nEND:VEVENT\r\n")).unwrap();
        assert_eq!(starts(&odd, "2026-01-01 00:00", "2026-02-01 00:00", chrono_tz::UTC), vec!["01-05 07:00", "01-06 07:00", "01-07 07:00"]);
        assert_eq!(facts(&odd).unwrap().last, at("2026-01-07 07:30").timestamp());

        // A rule nobody can read: the event stays, at its first date, open-ended.
        let broken = parse(&event("BEGIN:VEVENT\r\nUID:x\r\nDTSTART:20260105T080000Z\r\nRRULE:FREQ=SOMETIMES\r\nEND:VEVENT\r\n")).unwrap();
        assert_eq!(facts(&broken).unwrap().last, i64::MAX);
        assert_eq!(starts(&broken, "2026-01-01 00:00", "2026-02-01 00:00", chrono_tz::UTC), vec!["01-05 08:00"]);

        // A single event with no end takes no time but is still found.
        let instant = parse(&event("BEGIN:VEVENT\r\nUID:i\r\nDTSTART:20260105T080000Z\r\nEND:VEVENT\r\n")).unwrap();
        assert_eq!(starts(&instant, "2026-01-05 08:00", "2026-01-05 09:00", chrono_tz::UTC).len(), 1);
        assert_eq!(starts(&instant, "2026-01-05 08:01", "2026-01-05 09:00", chrono_tz::UTC).len(), 0);
    }
}
