// Browser test of the calendar against the throwaway server (see run.sh):
// the views, creating, opening, editing one occurrence, dragging, the
// schedule, birthdays from the demo contacts. Prints one line per check.
import puppeteer from "npm:puppeteer-core@23.11.1";

const OUT = Deno.args[0];
const BASE = Deno.env.get("DAVIT_URL") ?? "http://127.0.0.1:3941";
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
let failed = 0;
const check = (name: string, ok: boolean, extra = "") => {
  console.log(`${ok ? "ok  " : "FAIL"} ${name} ${ok ? "" : extra}`);
  if (!ok) failed++;
};

const browser = await puppeteer.launch({
  executablePath: Deno.env.get("CHROME") ?? "/usr/bin/google-chrome-stable",
  headless: true,
  args: ["--no-sandbox"],
});
const p = await browser.newPage();
// Set just before a request that is meant to be refused.
let expected400 = false;
await p.emulateTimezone("America/New_York");
p.on("pageerror", (e) => { console.log("PAGEERROR:", e.message); failed++; });
p.on("console", (m) => {
  const t = m.text();
  if (expected400 && t.includes("status of 400")) { expected400 = false; return; }
  if ((m.type() === "error" || m.type() === "warning") && !t.includes("401")) { console.log("CONSOLE:", t); failed++; }
});
const text = (sel: string) => p.$eval(sel, (e) => e.textContent || "");
const has = async (sel: string) => !!(await p.$(sel));
const clickText = async (sel: string, t: string) => {
  const ok = await p.evaluate((sel, t) => {
    const el = [...document.querySelectorAll(sel)].find((x) => x.textContent!.trim().includes(t)) as HTMLElement | undefined;
    if (el) el.click();
    return !!el;
  }, sel, t);
  if (!ok) { console.log("FAIL no element", sel, t); failed++; }
  await sleep(400);
};
const shot = (name: string) => p.screenshot({ path: `${OUT}/${name}.png` });
const api = (method: string, path: string, body?: unknown) =>
  p.evaluate(async (method, path, body) => {
    const r = await fetch(`/api${path}`, { method, headers: { "X-Davit": "1", "Content-Type": "application/json" }, body: body ? JSON.stringify(body) : undefined });
    return r.json();
  }, method, path, body);

await p.setViewport({ width: 1360, height: 900 });
await p.goto(BASE, { waitUntil: "load" });
await p.waitForSelector(".login-card");
await p.type("input[name=username]", "demo");
await p.type("input[name=password]", "demo-password-123");
await p.keyboard.press("Enter");
await p.waitForSelector(".row[data-id]");

// A weekly event to work with, made through the API the page uses.
const cal = (await api("GET", "/calendars")).calendars[0].id;
const tz = "America/New_York";
await api("POST", `/calendars/${cal}/events`, { tz, event: { title: "Stand-up", start: "2026-12-07T10:00", end: "2026-12-07T10:30", timezone: tz, busy: true, status: "confirmed", reminders: [10], repeat: { freq: "weekly", interval: 1, ends: "never" } } });
await api("POST", `/calendars/${cal}/events`, { tz, event: { title: "Flight AC 123 to Lisbon", start: "2026-12-09T07:00", end: "2026-12-09T09:45", timezone: tz, busy: true, status: "confirmed", reminders: [] } });

// ---- week view, from the app switcher
await clickText(".app-link", "Calendar");
await p.goto(`${BASE}/#/calendar/week/2026-12-08`);
await p.waitForSelector(".tg-ev");
await sleep(300);
check("week view shows the events", (await text(".tgrid")).includes("Stand-up") && (await text(".tgrid")).includes("Lisbon"));
check("birthdays from contacts are on top", (await text(".tg-allday")).includes("Ada Lovelace's birthday") && (await text(".tg-allday")).includes("Grace Hopper's birthday"));
check("the title names the month", (await text(".cal-head h1")).includes("December 2026"));
check("the mini month is there", await has(".mini .mini-day.inview"));
await shot("calendar-week");

// ---- a card, with its little scene
await clickText(".tg-ev", "Lisbon");
await p.waitForSelector(".popover .card-ev");
check("the flight card has its scene", await has(".popover .banner.theme-flight svg .plane"));
check("the card says when", (await text(".popover")).includes("Wednesday, December 9") && (await text(".popover")).includes("7:00am"));
await shot("calendar-card");
await p.keyboard.press("Escape");
await sleep(200);
await clickText(".tg-allday .chip-ev", "Ada Lovelace");
await p.waitForSelector(".popover .banner.theme-birthday");
check("a birthday card links to the contact", (await text(".popover")).includes("Open contact"));
await p.keyboard.press("Escape");

// ---- editing one occurrence of the series
await clickText(".tg-ev", "Stand-up");
await p.waitForSelector(".popover .card-ev");
check("the card describes the repeat", (await text(".popover")).includes("Weekly on Monday"));
await p.click('.popover .icon-btn[title="Edit event"]');
await p.waitForSelector(".ev-form");
const title = await p.$(".ev-title");
await title!.click({ clickCount: 3 });
await title!.type("Stand-up (moved)");
await p.click(".detail-head .btn.primary");
await p.waitForSelector("dialog[open] .scope");
check("saving a repeating event asks how far", (await text("dialog[open]")).includes("This and following events"));
await shot("calendar-scope");
await clickText("dialog[open] .btn", "OK");
await p.waitForSelector(".tg-ev");
await sleep(500);
const after = await api("GET", `/events?from=2026-12-06&to=2026-12-20&tz=${encodeURIComponent(tz)}`);
const names = after.events.filter((e: { title: string }) => e.title.startsWith("Stand")).map((e: { start: string; title: string }) => `${e.start} ${e.title}`);
check("only that occurrence changed", JSON.stringify(names) === JSON.stringify(["2026-12-07T10:00 Stand-up (moved)", "2026-12-14T10:00 Stand-up"]), JSON.stringify(names));

// ---- dragging an event an hour later
const flight = await p.evaluateHandle(() => [...document.querySelectorAll(".tg-ev")].find((x) => x.textContent!.includes("Lisbon")));
// The grid opens scrolled to just before the current time when the week
// holds today, so in the afternoon a morning event is out of sight behind
// the header. Bring it into view first, as a person would.
await flight.asElement()!.evaluate((e) => e.scrollIntoView({ block: "center" }));
await sleep(200);
const box = (await flight.asElement()!.boundingBox())!;
check("the event to drag is in view, not under the header", await p.evaluate((x, y) =>
  !!(document.elementFromPoint(x, y) as HTMLElement | null)?.closest(".tg-ev"), box.x + box.width / 2, box.y + 10));
await p.mouse.move(box.x + box.width / 2, box.y + 10);
await p.mouse.down();
await p.mouse.move(box.x + box.width / 2, box.y + 34, { steps: 4 });
await p.mouse.move(box.x + box.width / 2, box.y + 58, { steps: 4 });
await p.mouse.up();
await sleep(900);
const moved = (await api("GET", `/events?from=2026-12-09&to=2026-12-10&tz=${encodeURIComponent(tz)}`)).events.find((e: { title: string }) => e.title.includes("Lisbon"));
check("dragging moves the event", moved && moved.start === "2026-12-09T08:00" && moved.end === "2026-12-09T10:45", JSON.stringify(moved));

// ---- quick create by clicking an empty hour
await p.evaluate(() => { document.querySelector(".tg-scroll")!.scrollTop = 12 * 48; });
const col = (await (await p.$$(".tg-col"))[4].boundingBox())!;
await p.mouse.click(col.x + col.width / 2, col.y + 14 * 48 + 10);
await p.waitForSelector(".popover .quick");
check("clicking an hour offers a new event there", (await text(".popover")).includes("2:00pm"));
await p.type(".popover .quick input", "Dentist");
await p.keyboard.press("Enter");
await sleep(900);
check("quick create saves it", (await text(".tgrid")).includes("Dentist"));

// ---- month view and the schedule
await p.keyboard.press("m");
await p.waitForSelector(".month .mrow");
await sleep(400);
check("month view by keyboard", (await text(".month")).includes("Dentist") && (await text(".cal-head h1")).includes("December 2026"));
await shot("calendar-month");
await p.keyboard.press("a");
await p.waitForSelector(".agenda");
await sleep(300);
check("the schedule lists the days", (await text(".agenda")).includes("Lisbon") && (await text(".agenda")).includes("birthday"));
await shot("calendar-schedule");

// ---- a new calendar with its colour, and the editor for a new event
await p.click('.sidebar .icon-btn[title="New calendar"]');
await p.waitForSelector("dialog[open] .swatches");
await p.type("dialog[open] input", "Family");
await p.click('dialog[open] .swatch-pick[title="Grape"]');
await clickText("dialog[open] .btn", "Create");
await sleep(600);
check("a new calendar appears in the list", (await text(".sidebar")).includes("Family"));
await p.goto(`${BASE}/#/calendar/new`);
await p.waitForSelector(".ev-form");
await p.type(".ev-title", "Birthday party");
await sleep(200);
check("the repeat list offers the usual choices", (await p.$$eval(".times select option", (o) => o.map((x) => x.textContent).join("|"))).includes("Every weekday"));
await shot("calendar-editor");
await p.click('.detail-head .icon-btn[title="Cancel"]');
await sleep(400);
check("leaving a changed new event asks first", (await text("dialog[open] h2")) === "Discard changes?");
await clickText("dialog[open] .btn", "Discard");
await sleep(300);

// ---- the time now runs across the whole week
const todayYmd = await p.evaluate(() => { const d = new Date(); return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`; });
await p.goto(`${BASE}/#/calendar/week/${todayYmd}`);
await p.waitForSelector(".tg-col.today");
await sleep(400);
const lines = await p.evaluate(() => {
  const across = document.querySelector(".now-across") as HTMLElement, line = document.querySelector(".now-line") as HTMLElement;
  const cols = document.querySelectorAll(".tg-col");
  const span = cols[6].getBoundingClientRect().right - cols[0].getBoundingClientRect().left;
  return [!across.hidden && Math.abs(across.getBoundingClientRect().width - span) < 2, !line.hidden && line.getBoundingClientRect().width < span / 2];
});
check("the time line crosses the week, strong on today", lines[0] && lines[1], JSON.stringify(lines));

// ---- an event in its own colour
const lisbon = (await api("GET", `/events?from=2026-12-09&to=2026-12-10&tz=${encodeURIComponent(tz)}`)).events.find((e: { title: string }) => e.title.includes("Lisbon"));
await p.goto(`${BASE}/#/calendar/edit/${lisbon.id}`);
await p.waitForSelector(".ev-form button.cal-dot");
await p.click(".ev-form button.cal-dot");
await clickText(".menu .menu-item", "Grape");
await p.click(".detail-head .btn.primary");
await sleep(900);
const recolored = (await api("GET", `/events?from=2026-12-09&to=2026-12-10&tz=${encodeURIComponent(tz)}`)).events.find((e: { title: string }) => e.title.includes("Lisbon"));
check("an event keeps its own colour", recolored.color === "darkorchid", JSON.stringify(recolored));
await p.goto(`${BASE}/#/calendar/week/2026-12-08`);
await p.waitForSelector(".tg-ev");
const bg = await p.evaluate(() => getComputedStyle([...document.querySelectorAll(".tg-ev")].find((x) => x.textContent!.includes("Lisbon"))!).backgroundColor);
check("and is drawn in it", bg === "rgb(153, 50, 204)", bg);

// ---- a colour theme for the whole of Davit
await p.goto(`${BASE}/#/settings/appearance`);
await p.waitForSelector(".theme-pick");
check("settings are grouped", (await text(".settings-nav")).includes("General") && (await text(".settings-nav")).includes("Calendar") && (await text(".settings-nav")).includes("Administration"));
await clickText(".theme-pick", "Ocean");
await sleep(500);
const accent = await p.evaluate(() => [document.documentElement.dataset.accent, getComputedStyle(document.documentElement).getPropertyValue("--accent").trim()]);
check("a theme changes the accent colour", accent[0] === "ocean" && accent[1] === "#1a6fd1", JSON.stringify(accent));
await shot("calendar-settings");
await p.reload({ waitUntil: "load" });
await p.waitForSelector(".theme-pick");
check("and is remembered", await p.evaluate(() => document.documentElement.dataset.accent === "ocean"));
await p.goto(`${BASE}/#/calendar/week/2026-12-08`);
await p.waitForSelector(".tg-ev");
await sleep(300);
await shot("calendar-ocean");
await p.goto(`${BASE}/#/settings/appearance`);
await p.waitForSelector(".theme-pick");
await clickText(".theme-pick", "Teal");

// ---- right click: colour, answer, delete
const invitedCal = (await api("GET", "/calendars")).calendars[0].id;
const meContact = (await api("GET", `/books/${(await api("GET", "/session")).books[0].id}/contacts`)).contacts.find((c: { name: string }) => c.name === "Ada Lovelace");
await api("PUT", "/account/me", { contactId: meContact.id });
const invite = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:invite-1\r\nDTSTAMP:20261101T000000Z\r\nDTSTART:20261211T150000Z\r\nDTEND:20261211T160000Z\r\nSUMMARY:Board meeting\r\nORGANIZER;CN=Boss:mailto:boss@example.com\r\nATTENDEE;CN=Ada;RSVP=TRUE:mailto:ada@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
await p.evaluate(async (cal, body) => { await fetch(`/api/calendars/${cal}/import`, { method: "POST", headers: { "X-Davit": "1" }, body }); }, invitedCal, invite);
await p.goto(`${BASE}/#/calendar/week/2026-12-08`);
await p.waitForSelector(".tg-ev");
await sleep(300);
const board = await p.evaluateHandle(() => [...document.querySelectorAll(".tg-ev")].find((x) => x.textContent!.includes("Board meeting")));
const bb = (await board.asElement()!.boundingBox())!;
await p.mouse.click(bb.x + 20, bb.y + 10, { button: "right" });
await p.waitForSelector(".menu .menu-rsvp");
check("right click offers an answer, colours, edit and delete", !(await p.$eval(".menu .rsvp-btn", (b) => (b as HTMLButtonElement).disabled)) && (await p.$$(".menu .color-dot")).length === 13 && (await text(".menu")).includes("Delete"));
await shot("calendar-menu");
await clickText(".menu .rsvp-btn", "Maybe");
await sleep(800);
const answered = (await api("GET", `/events?from=2026-12-11&to=2026-12-12&tz=${encodeURIComponent(tz)}`)).events.find((e: { title: string }) => e.title === "Board meeting");
check("answering maybe is recorded", answered.rsvp === "tentative", JSON.stringify(answered));
const dentist = await p.evaluateHandle(() => [...document.querySelectorAll(".tg-ev")].find((x) => x.textContent!.includes("Dentist")));
const db2 = (await dentist.asElement()!.boundingBox())!;
await p.mouse.click(db2.x + 20, db2.y + 10, { button: "right" });
await p.waitForSelector(".menu .color-dot");
check("an event that is not an invitation cannot be answered", await p.$eval(".menu .rsvp-btn", (b) => (b as HTMLButtonElement).disabled));
await p.click('.menu .color-dot[title="Basil"]');
await sleep(900);
const green = (await api("GET", `/events?from=2026-12-10&to=2026-12-11&tz=${encodeURIComponent(tz)}`)).events.find((e: { title: string }) => e.title === "Dentist");
check("recolouring from the menu", green.color === "forestgreen", JSON.stringify(green));
const dentist2 = await p.evaluateHandle(() => [...document.querySelectorAll(".tg-ev")].find((x) => x.textContent!.includes("Dentist")));
const db3 = (await dentist2.asElement()!.boundingBox())!;
await p.mouse.click(db3.x + 20, db3.y + 10, { button: "right" });
await p.waitForSelector(".menu .color-dot");
await clickText(".menu .menu-item", "Delete");
await sleep(900);
check("deleting from the menu", !(await text(".tgrid")).includes("Dentist"));

// ---- subscribing by address (the download is fenced off from this machine)
await p.goto(`${BASE}/#/calendar/week/2026-12-08`);
await p.waitForSelector(".tg-ev");
await p.click('.sidebar .icon-btn[title="Subscribe by address"]');
await p.waitForSelector("dialog[open] input[type=url]");
await p.type("dialog[open] input[type=url]", "webcal://127.0.0.1/family.ics");
expected400 = true;
await clickText("dialog[open] .btn", "Subscribe");
await sleep(800);
check("a subscription that cannot be fetched says why", (await text("#toasts")).includes("not on the public internet") && await has("dialog[open]"), await text("#toasts"));
await shot("calendar-subscribe");
await clickText("dialog[open] .btn", "Cancel");
await p.goto(`${BASE}/#/settings/subscriptions`);
await p.waitForSelector(".settings-body .card");
check("subscriptions have a settings page", (await text(".settings-body")).includes("Subscribe by address") && await p.evaluate(() => document.body.classList.contains("app-calendar")));

// ---- guests and invitations
await p.goto(`${BASE}/#/settings/invitations`);
await p.waitForSelector(".settings-body select");
check("invitation settings offer providers", (await p.$$eval(".settings-body select option", (o) => o.map((x) => x.textContent).join("|"))).includes("iCloud Mail") && (await text(".settings-body")).includes("app password"));
await shot("calendar-invitations");
await p.goto(`${BASE}/#/calendar/new`);
await p.waitForSelector(".guest-add input");
await p.type(".ev-title", "Planning");
await p.type(".guest-add input", "grac");
await p.waitForSelector(".guest-suggest .suggest-row");
check("typing part of a name suggests contacts", (await text(".guest-suggest")).includes("Grace Hopper") && (await text(".guest-suggest")).includes("grace@example.com"));
await p.keyboard.press("Enter");
await sleep(200);
check("a guest from the contacts is named", (await text(".guest-list")).includes("Grace Hopper"));
await p.type(".guest-add input", "Alan Turing");
await clickText(".guest-add .btn", "Add");
check("a contact's name is enough to invite them", (await text(".guest-list")).includes("alan@example.org"));
check("the organiser is listed first", (await p.$eval(".guest-list .guest", (g) => g.classList.contains("organizer"))) && (await text(".guest-list")).includes("Organiser"));
await p.type(".guest-add input", "ada@example.com");
await clickText(".guest-add .btn", "Add");
check("the organising address cannot be a guest, and says why", (await text("#toasts")).includes("the address the invitations come from") && !(await text(".guest-list .guest:not(.organizer)")).includes("ada@example.com"));
await p.type(".guest-add input", "grace@example.com");
await clickText(".guest-add .btn", "Add");
check("adding someone twice says so", (await text("#toasts")).includes("invited already"));
await clickText(".guest-add .btn", "Add");
check("Add with nothing typed says what to do", (await text("#toasts")).includes("Type a guest"));
check("without mail settings the editor says where to set them", (await text(".guests")).includes("Settings → Invitations"));
await shot("calendar-guests");
await p.click(".detail-head .btn.primary");
await p.waitForSelector("dialog[open]");
check("without mail set up, saving with guests says so and offers to set it up", (await text("dialog[open]")).includes("Invitations are not set up") && (await text("dialog[open]")).includes("Set up email"));
await clickText("dialog[open] .btn", "Save without emailing");
await sleep(900);
check("an event with guests saves without mail set up", (await text("#toasts")).includes("Event saved"));
// With mail set up (to a server that is not there), saving asks first.
await api("PUT", "/mail", { address: "demo@example.com", smtpHost: "127.0.0.1", smtpPort: 1, smtpSecurity: "none", secret: "x" });
const inTwoDays = await p.evaluate(() => { const d = new Date(Date.now() + 2 * 86400000); return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`; });
const planning = (await api("GET", `/events?from=${todayYmd}&to=${inTwoDays}&tz=${encodeURIComponent(tz)}`)).events.find((e: { title: string }) => e.title === "Planning");
await p.goto(`${BASE}/#/calendar/edit/${planning.id}`);
await p.waitForSelector(".guest-list .guest");
await p.type(".ev-title", " (moved)");
await p.click(".detail-head .btn.primary");
await p.waitForSelector("dialog[open]");
check("changing the event offers the update to the guests", (await text("dialog[open]")).includes("The other guests get the update."));
await clickText("dialog[open] .btn", "Don't send");
await sleep(900);
check("and saves without sending when told not to", (await text("#toasts")).includes("Event saved") && !(await text("#toasts")).includes("Emailed"));
// The event starts at the next full hour, which near midnight is tomorrow.
await p.goto(`${BASE}/#/calendar/day/${planning.start.slice(0, 10)}`);
await p.waitForSelector(".tg-ev");
await clickText(".tg-ev", "Planning");
await p.waitForSelector(".popover .card-guests");
check("the card lists everyone and their answers", (await text(".popover .card-guests")).includes("3 people · 1 yes · 2 waiting") && (await text(".popover .card-guests")).includes("ada@example.com · organiser") && (await text(".popover .card-guests")).includes("Alan Turing"));
await p.keyboard.press("Escape");

// ---- the sidebar lists the calendars whatever page Davit is opened on
for (const page of ["settings/notifications", "settings/feeds", "calendar/new"]) {
  await p.goto(`${BASE}/#/${page}`);
  await p.reload({ waitUntil: "load" });
  await sleep(1000);
  const listed = await p.evaluate(() => [...document.querySelectorAll(".cal-item .nav-label")].map((e) => e.textContent));
  check(`the sidebar lists the calendars once each on ${page}`, ["Calendar", "Family", "Birthdays"].every((n) => listed.filter((x) => x === n).length === 1), JSON.stringify(listed));
}
// Leaving for the contacts while they load does not bring them along.
await p.goto(`${BASE}/#/settings/notifications`);
await p.reload({ waitUntil: "domcontentloaded" });
await p.waitForSelector(".cal-item");
await p.evaluate(() => { location.hash = "#/"; });
await sleep(1000);
check("the contacts' sidebar has no calendars in it", (await p.$$(".cal-item")).length === 0);

// ---- a calendar feed: made, read without signing in, revoked
await p.goto(`${BASE}/#/settings/feeds`);
await p.waitForSelector(".settings-body .card-foot");
await clickText(".btn", "Create feed");
await p.waitForSelector("dialog[open]");
await p.type("dialog[open] input[maxlength]", "Homepage");
await shot("feed-new");
await clickText("dialog[open] label.check", "All my calendars");
check("a feed can hold chosen calendars", (await text("dialog[open] .feed-calendars")).includes("Calendar") && await p.$eval("dialog[open] .feed-calendars", (e) => !(e as HTMLElement).hidden));
await clickText("dialog[open] .feed-calendars label.check", "Calendar");
await clickText("dialog[open] .btn", "Create");
await sleep(500);
const feedUrl = await p.evaluate(() => (document.querySelector("dialog[open]")!.textContent!.match(/https?:\/\/[^\s]+?\.ics/) || [""])[0]);
check("the feed's address is shown", /\/feed\/[A-Za-z0-9_-]{43}\.ics$/.test(feedUrl), feedUrl);
await clickText("dialog[open] .btn", "Done");
await sleep(400);
const feedText = await (await fetch(feedUrl)).text();
check("the feed is read by its address alone", feedText.startsWith("BEGIN:VCALENDAR") && feedText.includes("BEGIN:VEVENT") && feedText.includes("Ada Lovelace's birthday") && !feedText.includes("ATTENDEE"));
await p.reload({ waitUntil: "load" });
await p.waitForSelector(".settings-body .table");
check("the feed is listed with what it shows, not its address", (await text(".settings-body .table")).includes("Calendar · birthdays") && !(await text(".settings-body")).includes("/feed/"), await text(".settings-body .table"));
await shot("feeds");
await clickText(".settings-body .table .btn", "Revoke");
await clickText("dialog[open] .btn", "Revoke");
await sleep(500);
check("a revoked feed is gone", (await text(".settings-body")).includes("No feeds yet.") && (await fetch(feedUrl)).status === 404);

// ---- notifications
await p.goto(`${BASE}/#/settings/notifications`);
await p.waitForSelector(".settings-body .card");
check("notification settings explain the browser's part", (await text(".settings-body")).includes("Show reminders while Davit is open") && (await text(".settings-body")).includes("Birthdays and anniversaries"));
await shot("calendar-notifications");
await clickText(".settings-body label.check", "Offer phones a Birthdays calendar");
await sleep(400);
check("the phone's birthday reminders appear once it is offered", (await text(".settings-body")).includes("Phones remind me on the day") && (await text(".settings-body")).includes("tick Birthdays"));
const ahead = await p.evaluateHandle(() => [...document.querySelectorAll(".settings-body .field")].find((f) => f.textContent!.includes("And ahead of it"))!.querySelector("select"));
await (ahead.asElement() as import("npm:puppeteer-core@23.11.1").ElementHandle<HTMLSelectElement>).select("7");
await sleep(400);
const phoneBirthdays = await p.evaluate(async () => (await (await fetch("/api/session")).json()).settings);
check("offering birthdays to phones is saved", phoneBirthdays.birthdayCalendar === true && phoneBirthdays.birthdayAhead === 7, JSON.stringify(phoneBirthdays));
await shot("birthdays-for-phones");
await clickText(".settings-body label.check", "Offer phones a Birthdays calendar");
await sleep(400);
check("and can be taken back", !(await text(".settings-body")).includes("Phones remind me on the day"));
// A reminder due a minute from now shows (here, inside the page).
// Rounded down to the minute, the reminder falls 30 to 90 seconds after now.
const soon = new Date(Date.now() + 150000);
const stamp = (d: Date) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}T${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
await api("POST", `/calendars/${cal}/events`, { tz, event: { title: "Call the dentist", start: stamp(soon), end: stamp(new Date(soon.getTime() + 1800000)), timezone: tz, busy: true, status: "confirmed", reminders: [1] } });
await p.goto(`${BASE}/#/calendar/day/${todayYmd}`);
await p.reload({ waitUntil: "load" });
await p.waitForSelector(".tg-col");
await p.waitForFunction(() => document.querySelector("#toasts")!.textContent!.includes("Call the dentist"), { timeout: 150000 });
check("a reminder appears when it is due", (await text("#toasts")).includes("Call the dentist"));

// ---- working hours shade the rest of the day
await p.goto(`${BASE}/#/settings/calendar`);
await p.waitForSelector(".hours-row .time-field");
const [fromField, toField] = await p.$$(".hours-row .time-field");
await fromField.click({ clickCount: 3 });
await fromField.type("8:30am");
await p.keyboard.press("Enter");
await toField.click({ clickCount: 3 });
await toField.type("4pm");
await p.keyboard.press("Enter");
await sleep(600);
await shot("calendar-work-settings");
await p.goto(`${BASE}/#/calendar/week/2026-12-08`);
await p.waitForSelector(".tg-ev");
const bands = await p.evaluate(() => [...document.querySelectorAll(".tg-col")].map((c) => [...c.querySelectorAll(".off-hours")].map((b) => `${(b as HTMLElement).style.top}+${(b as HTMLElement).style.height}`).join(" ")));
check("weekends are shaded all day, weekdays outside 8:30–16:00", bands[0] === "0px+1152px" && bands[1] === "0px+408px 768px+384px" && bands[6] === "0px+1152px", JSON.stringify(bands));
await shot("calendar-work-hours");
// Still possible to make an event in the evening.
await p.evaluate(() => { document.querySelector(".tg-scroll")!.scrollTop = 17 * 48; });
const evening = (await (await p.$$(".tg-col"))[2].boundingBox())!;
await p.mouse.click(evening.x + evening.width / 2, evening.y + 19 * 48 + 10);
await p.waitForSelector(".popover .quick");
check("an event can still be made outside working hours", (await text(".popover")).includes("7:00pm"));
await p.keyboard.press("Escape");

// ---- 24-hour clock
await p.goto(`${BASE}/#/settings/appearance`);
await p.waitForSelector(".settings-body select");
await p.evaluate(() => {
  const sel = [...document.querySelectorAll(".settings-body select")].find((s) => s.textContent!.includes("24-hour")) as HTMLSelectElement;
  sel.value = "24"; sel.dispatchEvent(new Event("change"));
});
await sleep(600);
await p.goto(`${BASE}/#/calendar/week/2026-12-08`);
await p.waitForSelector(".tg-ev");
check("24-hour times in the grid", (await text(".hours")).includes("13:00") && !(await text(".hours")).includes("pm") && (await text(".tgrid")).includes("08:00 – 10:45"), await text(".hours"));
await p.goto(`${BASE}/#/calendar/new`);
await p.waitForSelector(".time-field");
const startField = (await p.$$(".time-field"))[0];
await startField.click({ clickCount: 3 });
await p.waitForSelector(".time-list:not([hidden]) .time-opt");
check("the time list follows the setting", (await text(".time-list:not([hidden])")).includes("13:30"));
await startField.type("3:15pm");
await p.keyboard.press("Enter");
await sleep(200);
check("a time typed in 12-hour form is understood", (await p.$eval(".time-field", (i) => (i as HTMLInputElement).value)) === "15:15" && (await p.$$eval(".time-field", (f) => (f[1] as HTMLInputElement).value)) === "16:15");
await shot("calendar-24h-editor");
await p.click('.detail-head .icon-btn[title="Cancel"]');
await sleep(300);
if (await has("dialog[open]")) await clickText("dialog[open] .btn", "Discard");
await p.goto(`${BASE}/#/settings/appearance`);
await p.waitForSelector(".settings-body select");
await p.evaluate(() => {
  const sel = [...document.querySelectorAll(".settings-body select")].find((s) => s.textContent!.includes("24-hour")) as HTMLSelectElement;
  sel.value = "12"; sel.dispatchEvent(new Event("change"));
});
await sleep(600);

// ---- phone width
await p.setViewport({ width: 400, height: 820 });
await p.goto(`${BASE}/#/calendar/agenda/2026-12-06`);
await p.waitForSelector(".agenda");
await sleep(300);
await shot("calendar-mobile");
await p.goto(`${BASE}/#/calendar/week/2026-12-08`);
await p.waitForSelector(".tg-ev");
await sleep(300);
await shot("calendar-mobile-week");

console.log(failed ? `${failed} FAILED` : "ALL OK");
await browser.close();
if (failed) Deno.exit(1);
