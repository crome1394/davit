// Browser test of the contact list, contact page and editor details:
// returning to the list, selecting, labels, columns, editing in place.
// Runs against the throwaway server run.sh starts. One line per check.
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
p.on("pageerror", (e) => { console.log("PAGEERROR:", e.message); failed++; });
p.on("console", (m) => {
  const t = m.text();
  // 401 before sign-in, and the 409 the stale-page check provokes on purpose.
  if ((m.type() === "error" || m.type() === "warning") && !t.includes("401") && !t.includes("409")) { console.log("CONSOLE:", t); failed++; }
});
const text = (sel: string) => p.$eval(sel, (e) => e.textContent || "");
const clickText = async (sel: string, t: string) => {
  const ok = await p.evaluate((sel, t) => {
    const el = [...document.querySelectorAll(sel)].find((x) => x.textContent!.trim().includes(t)) as HTMLElement | undefined;
    if (el) el.click();
    return !!el;
  }, sel, t);
  if (!ok) { console.log("FAIL no element", sel, t); failed++; }
  await sleep(350);
};
const shot = (name: string) => p.screenshot({ path: `${OUT}/${name}.png` });
const rows = () => p.$$(".row[data-id]");
const selectedCount = () => p.$$eval(".row.selected", (els) => els.length);

await p.setViewport({ width: 1360, height: 700 });
await p.goto(BASE, { waitUntil: "load" });
await p.waitForSelector(".login-card");
await p.type("input[name=username]", "demo");
await p.type("input[name=password]", "demo-password-123");
await p.keyboard.press("Enter");
await p.waitForSelector(".row[data-id]");
await sleep(300);

// ---- shift selects a range, counted by position (starred contacts are
// listed twice: in their own section and again in the full list)
{
  const ids = await p.$$eval(".row[data-id]", (els) => els.map((e) => (e as HTMLElement).dataset.id));
  const stars = await p.$$eval(".list .section", (els) => Number((els[0]?.textContent || "").match(/\((\d+)\)/)?.[1] || 0));
  check("the demo list has a starred section", stars > 0);
  // Rows in the full list that are not starred: plain, listed once.
  const plain = ids.map((id, i) => i).filter((i) => i >= stars && ids.indexOf(ids[i]) === i && ids.lastIndexOf(ids[i]) === i);
  const [a, b, c] = [plain[0], plain[3], plain[1]];
  const between = (x: number, y: number) => new Set(ids.slice(Math.min(x, y), Math.max(x, y) + 1)).size;
  const bar = async () => (await p.$(".selbar strong")) ? await text(".selbar strong") : "0 selected";
  const shiftClick = async (i: number, sel = ".pick") => {
    await p.keyboard.down("Shift");
    await (await (await rows())[i].$(sel))!.click();
    await p.keyboard.up("Shift");
    await sleep(200);
  };

  await (await (await rows())[a].$(".pick"))!.click();
  await sleep(200);
  await shiftClick(b, ".name-text");
  check("shift-click on a row selects the rows between", (await bar()) === `${between(a, b)} selected`, await bar());
  check("shift-click does not select the page's text", await p.evaluate(() => getSelection()!.toString() === ""));
  check("shift-click stays on the list", (await p.evaluate(() => location.hash)) === "");
  await shiftClick(c);
  check("shift-click on a selected row deselects the rows between", (await bar()) === `${between(a, b) - between(b, c)} selected`, await bar());
  await p.keyboard.press("Escape");
  await sleep(200);
  check("escape clears the selection", (await selectedCount()) === 0);

  // From the starred section down into the full list: by position.
  await (await (await rows())[0].$(".pick"))!.click();
  await sleep(200);
  await shiftClick(a);
  check("a range from the starred section follows the rows on screen", (await bar()) === `${between(0, a)} selected`, await bar());
  await p.keyboard.press("Escape");
  await sleep(200);

  // From the second listing of a starred contact: the range starts there,
  // not at its copy in the starred section.
  const dup = ids.findIndex((id, i) => i >= stars && ids.indexOf(id) < stars);
  const after = plain.find((i) => i > dup)!;
  await (await (await rows())[dup].$(".pick"))!.click();
  await sleep(200);
  await shiftClick(after);
  check("a range from a starred contact's second listing starts there", (await bar()) === `${between(dup, after)} selected`, await bar());
  await p.keyboard.press("Escape");
  await sleep(200);

  // A shift-click with nothing selected selects just that row.
  await shiftClick(b);
  check("shift-click with nothing selected selects one row", (await bar()) === "1 selected", await bar());
  await p.keyboard.press("Escape");
  await sleep(200);

  // Keyboard: x, then shift+j twice.
  await (await rows())[a].focus();
  await p.keyboard.press("x");
  await p.keyboard.down("Shift");
  await p.keyboard.press("J");
  await p.keyboard.press("J");
  await p.keyboard.up("Shift");
  await sleep(200);
  check("shift+j extends the selection", (await bar()) === `${between(a, a + 2)} selected`, await bar());
  await p.keyboard.press("Escape");
  await sleep(200);
}

// ---- Back from the contact page and the editor returns to the same row
{
  await p.setViewport({ width: 1360, height: 480 });
  await sleep(200);
  const hash = () => p.evaluate(() => location.hash);
  const main = () => p.$eval("main", (m) => m.scrollTop);
  const focusedId = () => p.evaluate(() => (document.activeElement as HTMLElement).dataset?.id);
  const r = await rows();
  const target = r.length - 3;
  await r[target].evaluate((e) => e.scrollIntoView({ block: "center" }));
  await sleep(300);
  const scrolled = await main();
  const id = await r[target].evaluate((e) => (e as HTMLElement).dataset.id);
  check("the list is scrolled for this test", scrolled > 100, String(scrolled));
  await (await r[target].$(".name-text"))!.click();
  await p.waitForSelector(".hero");
  await clickText(".detail-head .btn", "Edit");
  await p.waitForSelector(".editor");
  await p.type('input[placeholder="Department"]', " Dept");
  await clickText(".detail-head .btn", "Save");
  await p.waitForSelector(".hero");
  await sleep(300);
  check("saving returns to the contact", (await hash()) === `#/c/${id}`, await hash());
  await p.click('.detail-head .icon-btn[title="Back"]');
  await p.waitForSelector(".row[data-id]");
  await sleep(300);
  check("Back after saving goes to the list, not the editor", (await hash()) === "", await hash());
  check("the list is scrolled where it was", Math.abs((await main()) - scrolled) < 4, `${await main()} vs ${scrolled}`);
  check("the opened contact's row has the focus", (await focusedId()) === id, String(await focusedId()));
  check("no Davit page is behind the list", await p.evaluate(() => history.state.depth === 0));

  // Edit straight from the list, then save: back on the list, same row.
  const r2 = await rows();
  await r2[target].hover();
  await (await r2[target].$('.icon-btn[title="Edit"]'))!.click();
  await p.waitForSelector(".editor");
  await p.type('input[placeholder="Department"]', "2");
  await p.keyboard.down("Control"); await p.keyboard.press("s"); await p.keyboard.up("Control");
  await p.waitForSelector(".row[data-id]");
  await sleep(400);
  check("saving an edit opened from the list returns to the list", (await hash()) === "", await hash());
  check("at the same place", Math.abs((await main()) - scrolled) < 4 && (await focusedId()) === id, `${await main()} ${await focusedId()}`);

  // Cancel goes back to the contact, and Back from there to the list.
  await (await (await rows())[target].$(".name-text"))!.click();
  await p.waitForSelector(".hero");
  await clickText(".detail-head .btn", "Edit");
  await p.waitForSelector(".editor");
  await p.click('.detail-head .icon-btn[title="Cancel"]');
  await p.waitForSelector(".hero");
  await sleep(300);
  check("cancel returns to the contact", (await hash()) === `#/c/${id}`, await hash());
  await p.goBack();
  await p.waitForSelector(".row[data-id]");
  await sleep(300);
  check("the browser's Back then goes to the list", (await hash()) === "", await hash());

  // A new contact: after saving, Back goes to the list.
  await p.keyboard.press("c");
  await p.waitForSelector(".editor");
  await p.type('input[placeholder="First name"]', "Backtest");
  await clickText(".detail-head .btn", "Save");
  await p.waitForSelector(".hero");
  await sleep(300);
  await p.click('.detail-head .icon-btn[title="Back"]');
  await sleep(400);
  check("Back from a new contact goes to the list", (await hash()) === "" && !!(await p.$(".row[data-id]")), await hash());
  await p.setViewport({ width: 1360, height: 700 });
  await sleep(200);
}

// ---- a pasted picture becomes the photo; pasted text stays text
{
  await p.goto(`${BASE}/#/`);
  await p.waitForSelector(".row[data-id]");
  await p.keyboard.press("c");
  await p.waitForSelector(".editor");
  await p.type('input[placeholder="First name"]', "Pasty");
  // Paste a picture with the focus outside any field, as Ctrl+V does.
  const paste = (target: string, withText: boolean) => p.evaluate(async (target, withText) => {
    const c = document.createElement("canvas");
    c.width = 400; c.height = 300;
    const g = c.getContext("2d")!;
    g.fillStyle = "#36c"; g.fillRect(0, 0, 400, 300);
    const blob: Blob = await new Promise((r) => c.toBlob((b) => r(b!), "image/png"));
    const dt = new DataTransfer();
    if (withText) dt.setData("text/plain", "some text");
    dt.items.add(new File([blob], "pasted.png", { type: "image/png" }));
    const el = target ? document.querySelector(target)! : document.body;
    const ev = new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true });
    el.dispatchEvent(ev);
    return ev.defaultPrevented;
  }, target, withText);
  check("the editor offers pasting a picture", (await text(".photo-edit")).includes("Paste or drop a picture"));
  const tookText = await paste('input[placeholder="Last name"]', true);
  await sleep(300);
  check("pasting text with a picture into a field leaves the photo alone", !tookText && !(await p.$(".photo-edit img")));
  const took = await paste("", false);
  await sleep(500);
  check("a pasted picture is taken", took && !!(await p.$(".photo-edit img")));
  await clickText(".detail-head .btn", "Save");
  await p.waitForSelector(".hero");
  await sleep(600);
  check("the pasted picture is saved as the photo, cropped square", await p.$eval(".hero .avatar img", (i) => (i as HTMLImageElement).naturalWidth === 300));
  // Pasting on any other page does nothing.
  check("pasting outside the editor is ignored", !(await paste("", false)));
}

// ---- labels for several contacts: remove as well as add
{
  await p.goto(`${BASE}/#/`);
  await p.waitForSelector(".row[data-id]");
  await sleep(300);
  // Three contacts in a row of the full list, after the starred section.
  const stars = await p.$$eval(".list .section", (els) => Number((els[0]?.textContent || "").match(/\((\d+)\)/)?.[1] || 0));
  const start = stars;
  await (await (await rows())[start].$(".pick"))!.click();
  await p.keyboard.down("Shift");
  await (await (await rows())[start + 5].$(".pick"))!.click();
  await p.keyboard.up("Shift");
  await sleep(200);
  const picked = await p.$$eval(".row.selected", (els) => [...new Set(els.map((e) => (e as HTMLElement).dataset.id))]);
  const labelsOf = () => p.evaluate(async (ids) => {
    const r = await fetch(`/api/books/${(await (await fetch("/api/session")).json()).books[0].id}/contacts`);
    const all = (await r.json()).contacts as { id: number; labels: string[] }[];
    all.sort((a, b) => a.id - b.id);
    const sorted = (c: { labels: string[] }) => [...c.labels].sort();
    return { picked: all.filter((c) => ids.includes(String(c.id))).map(sorted), others: all.filter((c) => !ids.includes(String(c.id))).map(sorted) };
  }, picked);
  const before = await labelsOf();
  const partial = ["Work", "Friends", "Family"].find((l) => before.picked.some((x) => x.includes(l)) && !before.picked.every((x) => x.includes(l)))!;
  check("the selection has a label only some of them carry", !!partial, JSON.stringify(before.picked));
  await p.click('.selbar .icon-btn[title="Labels"]');
  await p.waitForSelector("dialog[open] .label-pick-row");
  const state = (name: string) => p.evaluate((name) => {
    const row = [...document.querySelectorAll(".label-pick-row")].find((r) => r.textContent!.includes(name))!;
    const b = row.querySelector("input") as HTMLInputElement;
    return b.indeterminate ? "some" : b.checked ? "all" : "none";
  }, name);
  const clickLabel = async (name: string) => {
    await p.evaluate((name) => {
      const row = [...document.querySelectorAll(".label-pick-row")].find((r) => r.textContent!.includes(name))!;
      (row.querySelector("input") as HTMLInputElement).click();
    }, name);
    await sleep(100);
  };
  check("a label some of them have shows a dash", (await state(partial)) === "some");
  await clickLabel(partial);
  check("one click gives it to all", (await state(partial)) === "all");
  await clickLabel(partial);
  check("a second click takes it from all", (await state(partial)) === "none");
  await shot("labels-dialog");
  await p.type("dialog[open] .menu-form input", "Batch");
  await p.keyboard.press("Enter");
  await sleep(200);
  check("a new label is added to the list, ticked", (await state("Batch")) === "all");
  await clickText("dialog[open] .btn", "Apply");
  await sleep(800);
  check("the toast says what changed", (await text("#toasts")).includes(`Added Batch and removed ${partial} for ${picked.length} contacts.`), await text("#toasts"));
  const after = await labelsOf();
  check("the label is removed from every selected contact", after.picked.every((x) => !x.includes(partial)), JSON.stringify(after.picked));
  check("the new label is on every selected contact", after.picked.every((x) => x.includes("Batch")), JSON.stringify(after.picked));
  check("contacts that were not selected keep their labels", JSON.stringify(after.others) === JSON.stringify(before.others));
  const rest = (x: string[], drop: string) => JSON.stringify(x.filter((l) => l !== drop).sort());
  check("the other labels of the selected contacts are untouched", after.picked.every((x, i) => rest(x, "Batch") === rest(before.picked[i], partial)),
    JSON.stringify([before.picked, after.picked]));
  // Cancel changes nothing.
  await p.click('.selbar .icon-btn[title="Labels"]');
  await p.waitForSelector("dialog[open] .label-pick-row");
  await clickLabel("Batch");
  await clickText("dialog[open] .btn", "Cancel");
  await sleep(400);
  check("cancel leaves the labels as they were", JSON.stringify(await labelsOf()) === JSON.stringify(after));
  await p.keyboard.press("Escape");
  await sleep(200);
}

// ---- choosing the list's columns
{
  await p.goto(`${BASE}/#/`);
  await p.waitForSelector(".row[data-id]");
  await sleep(300);
  const heads = () => p.$$eval(".row.cols .cell.col", (els) => els.filter((e) => getComputedStyle(e).display !== "none").map((e) => e.textContent));
  check("the default columns", JSON.stringify(await heads()) === JSON.stringify(["Email", "Phone", "Job title and company", "Labels"]), JSON.stringify(await heads()));
  await p.click('.row.cols .icon-btn[title="Choose columns"]');
  await p.waitForSelector("dialog[open] .col-pick-row");
  const toggle = (name: string) => p.evaluate((name) => {
    const row = [...document.querySelectorAll(".col-pick-row")].find((r) => r.querySelector("label")!.textContent === name)!;
    (row.querySelector("input") as HTMLInputElement).click();
  }, name);
  const up = (name: string) => p.evaluate((name) => {
    const row = [...document.querySelectorAll(".col-pick-row")].find((r) => r.querySelector("label")!.textContent === name)!;
    (row.querySelector(".col-up") as HTMLElement).click();
  }, name);
  await toggle("Phone");
  await toggle("Birthday");
  await toggle("City");
  // Birthday starts below the chosen ones; move it to the top.
  for (let i = 0; i < 12; i++) await up("Birthday");
  await shot("columns-dialog");
  await clickText("dialog[open] .btn", "Save");
  await sleep(600);
  check("chosen columns are shown in the chosen order", JSON.stringify(await heads()) === JSON.stringify(["Birthday", "Email", "Job title and company", "Labels", "City"]), JSON.stringify(await heads()));
  const ada = await p.evaluate(() => {
    const row = [...document.querySelectorAll(".row[data-id]")].find((r) => r.textContent!.includes("Ada Lovelace"))!;
    return [row.querySelector(".col-birthday")!.textContent, row.querySelector(".col-city")!.textContent, !!row.querySelector(".col-phone")];
  });
  check("the new columns show the contact's birthday and city", ada[0] === "December 10, 1815" && ada[1] === "London" && ada[2] === false, JSON.stringify(ada));
  await shot("columns");
  await p.setViewport({ width: 1100, height: 700 });
  await sleep(300);
  check("a narrower window shows the first three", (await heads()).length === 3, JSON.stringify(await heads()));
  await p.setViewport({ width: 1360, height: 700 });
  await p.reload({ waitUntil: "load" });
  await p.waitForSelector(".row[data-id]");
  await sleep(300);
  check("the choice is kept with the account", (await heads())[0] === "Birthday");
  // Back to the defaults for the tests that follow.
  await p.click('.list-head .icon-btn[title="List options"]');
  await sleep(200);
  await clickText(".menu-item", "Choose columns");
  await p.waitForSelector("dialog[open] .col-pick-row");
  await clickText("dialog[open] .btn", "Reset");
  await clickText("dialog[open] .btn", "Save");
  await sleep(600);
  check("reset brings back the default columns", JSON.stringify(await heads()) === JSON.stringify(["Email", "Phone", "Job title and company", "Labels"]), JSON.stringify(await heads()));
}

// ---- the contact page lists every field, filled in or not
{
  await p.goto(`${BASE}/#/`);
  await p.waitForSelector(".row[data-id]");
  await clickText(".row[data-id] .name-text", "Ada Lovelace");
  await p.waitForSelector(".hero");
  await sleep(300);
  const labels = () => p.$$eval(".field-label", (els) => els.map((e) => e.textContent).filter(Boolean));
  const empties = () => p.$$eval(".frow.blank .field-label", (els) => els.map((e) => e.textContent));
  const all = await labels();
  const expected = ["Email", "Phone", "Address", "Website", "Chat", "Display name", "Prefix", "First name", "Middle name", "Last name", "Suffix",
    "Nickname", "Phonetic first name", "Phonetic last name", "Company", "Department", "Job title", "Birthday and dates", "Related people", "Custom fields", "Notes"];
  check("every field is listed", expected.every((l) => all.includes(l)), JSON.stringify(all));
  check("empty fields show a dash", (await empties()).includes("Middle name") && (await p.$eval('.frow.blank[data-field="middle"] .field-value', (e) => e.textContent)) === "—");
  check("filled fields show their value", (await p.$eval('.frow[data-field="given"] .field-value', (e) => e.textContent)) === "Ada");
  await shot("contact-all-fields");
  await p.click('.detail-head .icon-btn[title="More"]');
  await sleep(200);
  await clickText(".menu-item", "Hide empty fields");
  await sleep(600);
  check("empty fields can be hidden", (await empties()).length === 0 && (await labels()).includes("First name"));
  await p.click('.detail-head .icon-btn[title="More"]');
  await sleep(200);
  await clickText(".menu-item", "Show empty fields");
  await sleep(600);
  check("and shown again", (await empties()).includes("Middle name"));
}

// ---- double-click a value on the contact page to edit it there
{
  await p.goto(`${BASE}/#/`);
  await p.waitForSelector(".row[data-id]");
  await clickText(".row[data-id] .name-text", "Grace Hopper");
  await p.waitForSelector(".hero");
  await sleep(300);
  const hash = await p.evaluate(() => location.hash);
  const id = hash.split("/")[2];
  const card = () => p.evaluate(async (id) => (await (await fetch(`/api/contacts/${id}`)).json()), id);
  const before = await card();
  const val = (key: string) => p.$eval(`.frow[data-field="${key}"] .field-value`, (e) => e.textContent);
  const dbl = async (key: string, nth = 0) => {
    const rows = await p.$$(`.frow[data-field="${key}"] .field-value`);
    await rows[nth].click({ count: 2 });
    await sleep(200);
  };

  // An empty field: double-click, type, Enter.
  await dbl("middle");
  check("double-click opens the field for editing", !!(await p.$('.frow.editing[data-field="middle"] input')));
  await p.keyboard.type("Brewster");
  await p.keyboard.press("Enter");
  await sleep(800);
  check("Enter saves it", (await val("middle")) === "Brewster");
  check("still on the contact, not the editor", (await p.evaluate(() => location.hash)) === hash);
  const after = await card();
  // The display name follows the name parts, as it does in the editor.
  check("the save changed only that field (and the display name)", after.contact.middle === "Brewster" && after.contact.fullName === "Grace Brewster Hopper" &&
    JSON.stringify({ ...after.contact, middle: "", fullName: "" }) === JSON.stringify({ ...before.contact, middle: "", fullName: "" }));
  // Selecting text inside the open field leaves it open.
  await dbl("prefix");
  await p.keyboard.type("Rear Admiral");
  await (await p.$('.frow.editing input'))!.click({ count: 3 });
  await sleep(200);
  check("a triple-click inside the open field keeps it open", !!(await p.$('.frow.editing[data-field="prefix"] input')));
  await p.keyboard.press("Escape");
  await sleep(300);

  // Escape puts a field back.
  await dbl("given");
  await p.keyboard.type("XXX");
  await p.keyboard.press("Escape");
  await sleep(500);
  check("Escape cancels", (await val("given")) === "Grace" && (await card()).contact.given === "Grace");
  check("Escape in a field does not leave the page", (await p.evaluate(() => location.hash)) === hash);

  // Clicking elsewhere saves.
  await dbl("department");
  await p.keyboard.type("Navy");
  await p.click(".hero h1");
  await sleep(800);
  check("leaving the field saves it", (await val("department")) === "Navy" && (await card()).contact.department === "Navy");

  // An email: change its value and keep its type.
  const emailBefore = (await card()).contact.emails[0];
  await dbl("emails");
  const emailInput = await p.$('.frow.editing input[type="email"]');
  await emailInput!.click({ count: 3 });
  await p.keyboard.type("grace@navy.example");
  await p.keyboard.press("Enter");
  await sleep(800);
  const em = (await card()).contact.emails[0];
  check("an email is edited in place, its label kept", em.value === "grace@navy.example" && em.type === emailBefore.type, JSON.stringify(em));

  // Add another phone with the + button.
  const phones = (await card()).contact.phones.length;
  await p.hover('.frow[data-field="phones"]');
  await p.click('.frow[data-field="phones"] .icon-btn[title="Add another phone"]');
  await sleep(200);
  await p.keyboard.type("+1 555 0999");
  await p.keyboard.press("Enter");
  await sleep(800);
  check("+ adds another phone", (await card()).contact.phones.length === phones + 1 && (await card()).contact.phones.at(-1).value === "+1 555 0999");

  // Clearing an entry removes it.
  const rows = await p.$$('.frow[data-field="phones"] .field-value');
  await rows[rows.length - 1].click({ count: 2 });
  await sleep(200);
  await p.keyboard.down("Control"); await p.keyboard.press("a"); await p.keyboard.up("Control");
  await p.keyboard.press("Backspace");
  await p.keyboard.press("Enter");
  await sleep(800);
  check("clearing an entry removes it", (await card()).contact.phones.length === phones);


  // A change made elsewhere is not overwritten.
  await dbl("suffix");
  await p.keyboard.type("PhD");
  await p.evaluate(async (id) => {
    const r = await (await fetch(`/api/contacts/${id}`)).json();
    r.contact.nickname = "Amazing Grace";
    await fetch(`/api/contacts/${id}`, { method: "PUT", headers: { "X-Davit": "1", "Content-Type": "application/json" }, body: JSON.stringify({ etag: r.etag, contact: r.contact }) });
  }, id);
  await p.keyboard.press("Enter");
  await sleep(1000);
  check("a stale page is told the contact changed elsewhere", (await p.$eval("dialog[open] h2", (e) => e.textContent).catch(() => "")) === "This contact changed elsewhere");
  await clickText("dialog[open] .btn", "OK");
  await sleep(600);
  const final = await card();
  check("and the other change is kept", final.contact.nickname === "Amazing Grace" && final.contact.suffix === "", JSON.stringify([final.contact.nickname, final.contact.suffix]));
  check("the page shows the current version", (await val("nickname")) === "Amazing Grace");
  await shot("inline-edit");
}

// ---- links on the contact page: one click follows, a double-click edits
{
  await p.goto(`${BASE}/#/`);
  await p.waitForSelector(".row[data-id]");
  await clickText(".row[data-id] .name-text", "Ada Lovelace");
  await p.waitForSelector('.frow[data-field="urls"] a');
  await p.evaluate(() => { (window as any).opened = []; window.open = ((u: string) => { (window as any).opened.push(u); return null; }) as any; });
  const opened = () => p.evaluate(() => (window as any).opened as string[]);
  await p.click('.frow[data-field="urls"] a');
  await sleep(600);
  check("a single click on a website opens it", JSON.stringify(await opened()) === JSON.stringify(["https://example.com/ada"]), JSON.stringify(await opened()));
  await p.click('.frow[data-field="urls"] a', { count: 2 });
  await sleep(600);
  check("a double-click edits it instead", !!(await p.$('.frow.editing[data-field="urls"] input')) && (await opened()).length === 1, JSON.stringify(await opened()));
  await shot("inline-edit-open");
  await p.keyboard.press("Escape");
  await sleep(300);
}

// ---- previous and next on the contact page follow the list
{
  await p.setViewport({ width: 1360, height: 480 });
  await p.goto(`${BASE}/#/`);
  await p.waitForSelector(".row[data-id]");
  await sleep(300);
  // Narrow the list to the "Work" label: the order to step through.
  await clickText(".sidebar .nav-item", "Work");
  await p.waitForSelector(".row[data-id]");
  await sleep(300);
  const ids = await p.$$eval(".row[data-id]", (els) => els.map((e) => (e as HTMLElement).dataset.id));
  const hash = () => p.evaluate(() => location.hash);
  await (await (await rows())[0].$(".name-text"))!.click();
  await p.waitForSelector(".stepper");
  await sleep(300);
  check("the page says where it is in the list", (await text(".step-count")) === `1 of ${ids.length}`, await text(".step-count"));
  check("previous is disabled on the first", await p.$eval('.stepper .icon-btn[title="Previous contact"]', (b) => (b as HTMLButtonElement).disabled));
  await p.click('.stepper .icon-btn[title="Next contact"]');
  await p.waitForSelector(".hero");
  await sleep(400);
  check("next opens the next contact in the list", (await hash()) === `#/c/${ids[1]}` && (await text(".step-count")) === `2 of ${ids.length}`, await hash());
  await p.keyboard.press("j");
  await sleep(500);
  await shot("stepper");
  check("j goes to the next one", (await hash()) === `#/c/${ids[2]}`, await hash());
  await p.keyboard.press("ArrowLeft");
  await sleep(500);
  check("left arrow goes back one", (await hash()) === `#/c/${ids[1]}`, await hash());
  // Edit in place, then move on: the edit is saved on the way.
  await (await p.$('.frow[data-field="suffix"] .field-value'))!.click({ count: 2 });
  await sleep(200);
  await p.keyboard.type("Jr");
  await p.click('.stepper .icon-btn[title="Next contact"]');
  await sleep(900);
  check("moving on saves an open field", (await hash()) === `#/c/${ids[2]}` &&
    (await p.evaluate(async (id) => (await (await fetch(`/api/contacts/${id}`)).json()).contact.suffix, ids[1])) === "Jr");
  check("and shows the next contact, not the saved one", (await text(".step-count")) === `3 of ${ids.length}`);
  await p.click('.detail-head .icon-btn[title="Back"]');
  await p.waitForSelector(".row[data-id]");
  await sleep(400);
  check("Back from there returns to the list", (await hash()).startsWith("#/label/"), await hash());
  check("on the last contact seen", (await p.evaluate(() => (document.activeElement as HTMLElement).dataset?.id)) === ids[2]);
  await p.setViewport({ width: 1360, height: 700 });
}

// ---- filter the list by label
{
  await p.goto(`${BASE}/#/`);
  await p.waitForSelector(".row[data-id]");
  await sleep(300);
  const all = await p.evaluate(async () => {
    const book = (await (await fetch("/api/session")).json()).books[0].id;
    return (await (await fetch(`/api/books/${book}/contacts`)).json()).contacts as { id: number; name: string; labels: string[] }[];
  });
  const listed = () => p.$$eval(".list > .row[data-id]", (els) => [...new Set(els.map((e) => Number((e as HTMLElement).dataset.id)))].sort((a, b) => a - b));
  const want = (pred: (l: string[]) => boolean) => all.filter((c) => pred(c.labels)).map((c) => c.id).sort((a, b) => a - b);
  const tick = async (name: string) => {
    await p.evaluate((name) => {
      const row = [...document.querySelectorAll(".filter-check")].find((r) => r.textContent!.trim() === name)!;
      (row.querySelector("input") as HTMLInputElement).click();
    }, name);
    await sleep(250);
  };
  check("the list has a labels filter button with the label symbol", !!(await p.$('.filterbar .filter-btn[title="Filter by label"] svg.icon')));
  await p.click('.filter-btn[title="Filter by label"]');
  await p.waitForSelector(".filter-menu");
  await tick("Family");
  check("one label shows only its contacts", JSON.stringify(await listed()) === JSON.stringify(want((l) => l.includes("Family"))), JSON.stringify(await listed()));
  check("the menu stays open while ticking", !!(await p.$(".filter-menu")));
  await tick("Friends");
  check("two labels show contacts with either", JSON.stringify(await listed()) === JSON.stringify(want((l) => l.includes("Family") || l.includes("Friends"))));
  await p.evaluate(() => (document.querySelectorAll(".filter-mode input")[1] as HTMLInputElement).click());
  await sleep(250);
  check("'all of them' shows contacts with both", JSON.stringify(await listed()) === JSON.stringify(want((l) => l.includes("Family") && l.includes("Friends"))));
  check("a filtered list has no separate starred section", !(await p.$(".list .section")));
  await shot("label-filter");
  await p.keyboard.press("Escape");
  await sleep(200);
  check("the button names the chosen labels", (await text(".filter-btn.active")).includes("Family + Friends"), await text(".filter-btn"));
  check("the count says how many of how many", /\(\d+ of \d+\)/.test(await text(".list-head h1")), await text(".list-head h1"));
  // The filter survives opening a contact and coming back.
  const first = (await listed())[0];
  await (await p.$(".list > .row[data-id] .name-text"))!.click();
  await p.waitForSelector(".hero");
  await p.click('.detail-head .icon-btn[title="Back"]');
  await p.waitForSelector(".filterbar");
  await sleep(300);
  check("the filter is kept after opening a contact", (await listed())[0] === first && !!(await p.$(".filter-btn.active")));
  // Contacts without labels.
  await p.click('.filter-btn[title="Filter by label"]');
  await p.waitForSelector(".filter-menu");
  await clickText(".filter-foot .btn", "Clear");
  await tick("No label");
  check("'No label' shows contacts without any", JSON.stringify(await listed()) === JSON.stringify(want((l) => l.length === 0)), JSON.stringify(await listed()));
  await p.keyboard.press("Escape");
  await clickText(".filterbar .btn", "Clear filters");
  await sleep(300);
  check("clear filters shows everyone again", (await listed()).length === all.length && !(await p.$(".filter-btn.active")));
}

// ---- filter the list on any field
{
  await p.goto(`${BASE}/#/`);
  await p.waitForSelector(".row[data-id]");
  await sleep(300);
  type C = { id: number; name: string; emails: string[]; phones: string[]; org: string; starred: boolean; extra: Record<string, string | string[]> };
  const all: C[] = await p.evaluate(async () => {
    const book = (await (await fetch("/api/session")).json()).books[0].id;
    return (await (await fetch(`/api/books/${book}/contacts`)).json()).contacts;
  });
  const listed = () => p.$$eval(".list > .row[data-id]", (els) => [...new Set(els.map((e) => Number((e as HTMLElement).dataset.id)))].sort((a, b) => a - b));
  const want = (pred: (c: C) => boolean) => all.filter(pred).map((c) => c.id).sort((a, b) => a - b);
  const same = async (pred: (c: C) => boolean) => JSON.stringify(await listed()) === JSON.stringify(want(pred));
  const addFilter = async (field: string, op: string, value = "") => {
    await p.click('.filter-btn[title="Filter by any field"]');
    await p.waitForSelector(".filter-form");
    await p.select('.filter-form select[aria-label="Field"]', field);
    await p.select('.filter-form select[aria-label="Condition"]', op);
    if (value) await p.type('.filter-form input[aria-label="Text"]', value);
    await shot("filter-form");
    await clickText(".filter-form .btn", "Add");
    await sleep(300);
  };
  const clearAll = async () => { await clickText(".filterbar .btn", "Clear filters"); await sleep(300); };

  await addFilter("email", "contains", "EXAMPLE.ORG");
  check("email contains, ignoring case", await same((c) => c.emails.some((e) => e.toLowerCase().includes("example.org"))), JSON.stringify(await listed()));
  check("the filter shows as a chip", (await text(".filter-chip")).includes('Email contains "EXAMPLE.ORG"'));
  await shot("field-filter");
  await addFilter("city", "is", "london");
  check("two filters must both match", await same((c) => c.emails.some((e) => e.toLowerCase().includes("example.org")) && ((c.extra.city as string[]) || []).some((x) => x.toLowerCase() === "london")));
  // Change the first one by clicking its chip.
  await p.click(".filter-chip-text");
  await p.waitForSelector(".filter-form");
  await p.select('.filter-form select[aria-label="Condition"]', "excludes");
  await clickText(".filter-form .btn", "Apply");
  await sleep(300);
  check("a chip can be changed", (await text(".filter-chip")).includes("doesn't contain"));
  await p.click('.filter-chip .icon-btn');
  await sleep(300);
  check("a chip's x removes it", (await p.$$(".filter-chip")).length === 1);
  await clearAll();

  await addFilter("birthday", "filled");
  check("birthday isn't empty", await same((c) => !!c.extra.birthday));
  await clearAll();
  await addFilter("birthday", "contains", "december");
  check("dates match by month name", await same((c) => /-12-/.test(String(c.extra.birthday || ""))));
  await clearAll();
  await addFilter("phone", "contains", "(555) 0100");
  check("phones match by their digits", await same((c) => c.phones.some((x) => x.replace(/\D/g, "").includes("5550100"))), JSON.stringify(await listed()));
  await clearAll();
  await addFilter("company", "empty");
  check("company is empty", await same((c) => !c.org));
  await clearAll();
  await addFilter("starred", "yes");
  check("starred contacts", await same((c) => c.starred));
  await clearAll();
  await addFilter("notes", "contains", "a");
  check("notes are searchable", await same((c) => String(c.extra.notes || "").toLowerCase().includes("a")));
  // With the labels filter too.
  await p.click('.filter-btn[title="Filter by label"]');
  await p.waitForSelector(".filter-menu");
  await p.evaluate(() => {
    const row = [...document.querySelectorAll(".filter-check")].find((r) => r.textContent!.trim() === "Work")!;
    (row.querySelector("input") as HTMLInputElement).click();
  });
  await sleep(300);
  await p.keyboard.press("Escape");
  check("field filters and labels combine", await same((c) => String(c.extra.notes || "").toLowerCase().includes("a") && (c as unknown as { labels: string[] }).labels.includes("Work")));
  await clearAll();
  check("all filters cleared", (await listed()).length === all.length && !(await p.$(".filter-chip")));
  // A field the old list did not know: middle name, after an edit.
  await addFilter("middle", "filled");
  check("middle name can be filtered", await same((c) => !!c.extra.middle));
  await clearAll();
}

// ---- start page: contacts or calendar
{
  await p.goto(`${BASE}/#/settings/appearance`);
  await p.waitForSelector('select[aria-label="Open Davit on"]');
  await p.select('select[aria-label="Open Davit on"]', "calendar");
  await sleep(600);
  await p.goto(`${BASE}/`, { waitUntil: "load" });
  await sleep(1200);
  check("the bare address opens the calendar when chosen", (await p.evaluate(() => location.hash)).startsWith("#/calendar"), await p.evaluate(() => location.hash));
  check("and the calendar is on screen", !!(await p.$(".app-calendar")) || (await p.evaluate(() => document.body.classList.contains("app-calendar"))));
  await p.goto(`${BASE}/#/starred`, { waitUntil: "load" });
  await sleep(800);
  check("a link to a page still opens that page", (await p.evaluate(() => location.hash)) === "#/starred");
  await p.goto(`${BASE}/#/settings/appearance`);
  await p.waitForSelector('select[aria-label="Open Davit on"]');
  await p.select('select[aria-label="Open Davit on"]', "contacts");
  await sleep(600);
  await p.goto(`${BASE}/`, { waitUntil: "load" });
  await p.waitForSelector(".row[data-id]");
  check("back to contacts as the start page", !(await p.evaluate(() => location.hash)).startsWith("#/calendar"));
}

// ---- kept filters come back in a new tab
{
  await p.goto(`${BASE}/#/`);
  await p.waitForSelector(".filterbar");
  await sleep(300);
  await p.click('.filter-btn[title="Filter by label"]');
  await p.waitForSelector(".filter-menu");
  const tickLabel = (name: string) => p.evaluate((name) => {
    const row = [...document.querySelectorAll(".filter-check")].find((r) => r.textContent!.trim() === name)!;
    (row.querySelector("input") as HTMLInputElement).click();
  }, name);
  await tickLabel("Family");
  await sleep(300);
  // Not kept yet: a new tab starts without it.
  const fresh = async () => {
    const q = await browser.newPage();
    await q.setViewport({ width: 1360, height: 700 });
    await q.goto(`${BASE}/#/`, { waitUntil: "load" });
    await q.waitForSelector(".filterbar");
    await sleep(500);
    const r = await q.evaluate(() => [document.querySelector(".filter-btn.active")?.textContent || "", document.querySelector(".list-head h1")!.textContent]);
    await q.close();
    return r;
  };
  check("without Keep, a new tab has no filter", (await fresh())[0] === "");
  await tickLabel("Keep filters next time");
  await sleep(600);
  await shot("keep-filters");
  await p.keyboard.press("Escape");
  check("the pin shows filters are kept", !!(await p.$(".filter-pin.on")));
  const kept = await fresh();
  check("kept filters come back in a new tab", kept[0].includes("Family") && /of/.test(kept[1]!), JSON.stringify(kept));
  // A change while kept is kept too.
  await p.click('.filter-btn[title="Filter by label"]');
  await p.waitForSelector(".filter-menu");
  await tickLabel("Friends");
  await sleep(600);
  await p.keyboard.press("Escape");
  check("a change to kept filters is kept", (await fresh())[0].includes("Friends"));
  // Stop keeping with the pin.
  await p.click(".filter-pin");
  await sleep(600);
  check("the pin stops keeping them", !(await p.$(".filter-pin.on")) && (await fresh())[0] === "");
  check("this tab still has its filter", !!(await p.$(".filter-btn.active")));
  await clickText(".filterbar .btn", "Clear filters");
  await sleep(300);
}

// ---- an address opens in Google Maps
{
  await p.goto(`${BASE}/#/`);
  await p.waitForSelector(".row[data-id]");
  await clickText(".row[data-id] .name-text", "Ada Lovelace");
  await p.waitForSelector('.frow[data-field="addresses"]');
  const link = await p.$eval('.frow[data-field="addresses"] a.map-link', (a) => [(a as HTMLAnchorElement).href, (a as HTMLAnchorElement).target, (a as HTMLAnchorElement).rel, getComputedStyle(a).visibility]);
  const url = new URL(link[0]);
  check("the address has a Google Maps button", url.origin + url.pathname === "https://www.google.com/maps/search/" && url.searchParams.get("api") === "1" &&
    url.searchParams.get("query") === "12 St James's Square, London, SW1Y 4JH, United Kingdom", link[0]);
  check("it opens in a new tab without telling Google where from", link[1] === "_blank" && link[2].includes("noopener") && link[2].includes("noreferrer"));
  check("it is always visible, not only on hover", link[3] === "visible");
  check("an empty address has no map button", !(await p.$('.frow.blank[data-field="addresses"] a.map-link')));
  // Its double-click does not open the address for editing.
  await p.evaluate(() => { window.open = (() => null) as any; });
  await p.$eval('.frow[data-field="addresses"] a.map-link', (a) => {
    a.addEventListener("click", (e) => e.preventDefault()); // stay on the page
    a.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
  });
  await sleep(300);
  check("double-clicking the map button does not start editing", !(await p.$(".frow.editing")));
  await shot("map-button");
}

console.log(failed ? `${failed} FAILED` : "ALL OK");
await browser.close();
if (failed) Deno.exit(1);
