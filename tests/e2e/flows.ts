// Browser test of the main flows against a throwaway server with the demo
// data loaded (see run.sh). Prints one line per check.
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
  // The first /api/session before sign-in answers 401 by design.
  if ((m.type() === "error" || m.type() === "warning") && !t.includes("401")) { console.log("CONSOLE:", t); failed++; }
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

await p.setViewport({ width: 1360, height: 900 });
await p.goto(BASE, { waitUntil: "load" });
await p.waitForSelector(".login-card");
await p.type("input[name=username]", "demo");
await p.type("input[name=password]", "wrong-password-xx");
await p.keyboard.press("Enter");
await sleep(700);
check("wrong password shows an error", await p.$eval(".form-error", (e) => !(e as HTMLElement).hidden && e.textContent!.includes("Wrong")));
await p.click("input[name=password]", { clickCount: 3 });
await p.type("input[name=password]", "demo-password-123");
await p.keyboard.press("Enter");
await p.waitForSelector(".row[data-id]");
await sleep(300);

// ---- create a contact: photo, custom phone label, birthday without a year
await p.keyboard.press("c");
await p.waitForSelector(".editor");
await p.type('input[placeholder="First name"]', "Zed");
await p.type('input[placeholder="Last name"]', "O'Test <b>");
await p.type('input[placeholder="Company"]', "Acme & Sons");
await p.type(".editor input[type=email]", "zed@example.com");
await p.type(".editor input[type=tel]", "+1 555 0200");
await clickText(".editor .btn", "Add birthday or date");
await p.select(".date-parts select", "2");
await p.type('.date-parts input[aria-label="Day"]', "29");
await clickText(".editor .btn", "Add phone");
const selects = await p.$$(".editor select.type");
await selects[2].select("custom");
await sleep(100);
await p.type(".editor input.custom-label:not([hidden])", "Boat");
const tels = await p.$$(".editor input[type=tel]");
await tels[1].type("555 0201");
await p.type(".editor textarea", "Line 1\nLine 2");
const png = await p.evaluate(() => {
  const c = document.createElement("canvas");
  c.width = 900; c.height = 600;
  const g = c.getContext("2d")!;
  g.fillStyle = "#c33"; g.fillRect(0, 0, 900, 600);
  g.fillStyle = "#fff"; g.fillRect(300, 150, 300, 300);
  return c.toDataURL("image/png").split(",")[1];
});
await Deno.writeFile(`${OUT}/photo.png`, Uint8Array.from(atob(png), (c) => c.charCodeAt(0)));
const fileInput = await p.$(".photo-edit input[type=file]");
await fileInput!.uploadFile(`${OUT}/photo.png`);
await sleep(600);
await shot("new-contact");
await clickText(".detail-head .btn", "Save");
await p.waitForSelector(".hero");
await sleep(600);
check("name is shown as text, not markup", (await text(".hero h1")) === "Zed O'Test <b>");
check("photo is cropped square and shown", await p.$eval(".hero .avatar img", (i) => (i as HTMLImageElement).naturalWidth === 600));
const details = await p.$$eval(".card", (els) => els.map((e) => e.textContent).join(" "));
check("birthday without a year", details.includes("February 29") && !details.includes("1604"), details);
check("custom phone label", details.includes("Boat"), details);
check("notes keep their lines", (await text(".notes")) === "Line 1\nLine 2");

// ---- labels, edit, history, QR
await clickText(".chip.add", "Add label");
await clickText(".menu-item", "Family");
check("label added from the contact page", (await text(".hero .chips")).includes("Family"));
await clickText(".detail-head .btn", "Edit");
await p.waitForSelector(".editor");
await p.type('input[placeholder="Job title"]', "Tester");
await p.keyboard.down("Control"); await p.keyboard.press("s"); await p.keyboard.up("Control");
await p.waitForSelector(".hero");
await sleep(500);
check("edit saved and photo kept", (await text(".hero")).includes("Tester") && !!(await p.$(".hero .avatar img")));
await p.click('.detail-head .icon-btn[title="More"]');
await sleep(200);
await clickText(".menu-item", "History");
await p.waitForSelector(".history-item");
check("history lists earlier versions", (await p.$$(".history-item")).length >= 2);
await p.click(".history-item");
await sleep(400);
await shot("history");
await clickText(".dialog-foot .btn", "Close");
await p.click('.detail-head .icon-btn[title="More"]');
await sleep(200);
await clickText(".menu-item", "Show QR code");
await sleep(500);
check("QR code renders", await p.$eval("img.qr", (i) => (i as HTMLImageElement).naturalWidth > 100));
await clickText(".dialog-foot .btn", "Close");

// ---- leaving the editor with unsaved changes asks first
await clickText(".detail-head .btn", "Edit");
await p.waitForSelector(".editor");
await p.type('input[placeholder="Department"]', "X");
await p.click('.detail-head .icon-btn[title="Cancel"]');
await sleep(400);
check("discard prompt appears", (await text("dialog[open] h2")) === "Discard changes?");
await clickText("dialog[open] .btn", "Discard");
await sleep(400);
check("left the editor", !(await p.$(".editor")));

// ---- search, delete, undo
await p.goto(`${BASE}/#/`);
await p.waitForSelector(".row[data-id]");
await sleep(300);
const count = async () => (await text(".list-head h1")).match(/\((\d+)\)/)![1];
const before = await count();
await p.type(".search-input", "zed");
await sleep(300);
check("search narrows the list", (await p.$$(".row[data-id]")).length === 1);
await p.focus(".row[data-id]");
await p.keyboard.press("#");
await sleep(700);
await clickText(".toast-action", "Undo");
await sleep(700);
await p.click(".search-input", { clickCount: 3 });
await p.keyboard.press("Backspace");
await sleep(300);
check("undo brings the contact back", (await count()) === before, `${await count()} vs ${before}`);

// ---- merge and trash
await p.goto(`${BASE}/#/merge`);
await p.waitForSelector(".dupe");
await clickText(".dupe .btn", "Merge");
await sleep(800);
check("duplicates merged", (await text(".main")).includes("No duplicates found"));
await p.goto(`${BASE}/#/trash`);
await sleep(600);
check("the merged-away copy is in the trash", (await text(".main")).includes("Grace"));
await shot("trash");

// ---- settings: sync password, backup, two-step setup
await p.goto(`${BASE}/#/settings/sync`);
await sleep(500);
await clickText(".btn", "Create sync password");
await p.type("dialog[open] input", "Test phone");
await p.keyboard.press("Enter");
await sleep(600);
const shown = await p.$$eval("dialog[open] .copy-row code", (els) => els.map((e) => e.textContent));
check("sync password is shown once", shown.length === 3 && /^[a-z2-7]{5}(-[a-z2-7]{5}){4}$/.test(shown[2]!), JSON.stringify(shown));
await Deno.writeTextFile(`${OUT}/sync-password.txt`, shown[2] ?? "");
await clickText("dialog[open] .btn", "Done");
await sleep(500);
check("sync password is listed", (await text(".table")).includes("Test phone"));

// ---- settings: a dashboard key, used, then revoked
await p.goto(`${BASE}/#/settings/dashboards`);
await sleep(500);
await clickText(".btn", "Create dashboard key");
await p.type("dialog[open] input", "Homepage");
await p.keyboard.press("Enter");
await sleep(600);
const dashKey = (await p.$$eval("dialog[open] .copy-row code", (els) => els.map((e) => e.textContent)))[0] ?? "";
check("dashboard key is shown once", /^davit_[A-Za-z0-9_-]{43}$/.test(dashKey), dashKey);
await clickText("dialog[open] .btn", "Done");
await sleep(500);
check("dashboard key is listed", (await text(".settings-body .table")).includes("Homepage"));
const withKey = (key: string) => p.evaluate(async (key) => {
  const r = await fetch("/api/dashboard", { credentials: "omit", headers: { "X-Api-Key": key } });
  return { status: r.status, body: await r.json() };
}, key);
const read = await withKey(dashKey);
check("the key reads the dashboard", read.status === 200 && read.body.contacts > 0, JSON.stringify(read));
await shot("dashboards");
await clickText(".settings-body .btn", "Revoke");
await clickText("dialog[open] .btn", "Revoke");
await sleep(500);
check("revoked key is gone from the list", (await text(".settings-body")).includes("No dashboard keys yet."));
check("revoked key stops working", (await withKey(dashKey)).status === 401);

await p.goto(`${BASE}/#/settings/backups`);
await sleep(500);
await clickText(".btn", "Back up now");
await sleep(1500);
check("backup is listed", (await text(".settings-body")).includes("-manual.zip"));
await shot("backups");

await p.goto(`${BASE}/#/settings/security`);
await sleep(500);
await clickText(".btn", "Turn on");
await sleep(600);
check("two-step setup shows a QR code", await p.$eval("dialog[open] img.qr", (i) => (i as HTMLImageElement).naturalWidth > 100));
await shot("two-step");
await clickText("dialog[open] .btn", "Cancel");
await shot("security");

// ---- letter strip
await p.goto(`${BASE}/#/`);
await p.waitForSelector(".jump button");
await sleep(300);
const strip = await p.$$eval(".jump button", (els) => els.map((e) => e.textContent).join(""));
check("letter strip lists # and A to Z", strip.startsWith("#ABC") && strip.includes("XYZ"), strip);
const jumped = await p.evaluate(() => {
  const b = [...document.querySelectorAll<HTMLElement>(".jump button:not(.none)")].pop()!;
  b.click();
  const row = document.activeElement as HTMLElement;
  return [b.textContent, row.dataset.letter, row.getBoundingClientRect().top < innerHeight];
});
check("a letter jumps to its first contact", jumped[0] === jumped[1] && jumped[2] === true, JSON.stringify(jumped));
await shot("letters");

// ---- a photo held as a web link (to an address that is refused)
const linked = await p.evaluate(async () => {
  const get = async (path: string, init: RequestInit = {}) =>
    (await fetch(`/api${path}`, { ...init, headers: { "X-Davit": "1" } })).json();
  const book = (await get("/session")).books[0].id;
  const card = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Yan Linked\r\nPHOTO:https://192.0.2.1/p.jpg\r\nEND:VCARD\r\n" +
    "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Xia Newformat\r\nBDAY:--0102\r\nEND:VCARD\r\n" +
    "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Wes\u0007 Junk\u200b\r\nEND:VCARD\r\n";
  return (await get(`/books/${book}/import`, { method: "POST", body: card })).created;
});
check("cards with a linked photo, in the newer format and with junk imported", linked === 3, String(linked));
await p.goto(`${BASE}/#/merge`);
await p.waitForSelector(".fix-photos");
check("linked photos are offered for download", (await text(".fix-photos")).includes("1 contact has a photo that is only a web link"));
await clickText(".fix-photos .btn", "Download photos");
await p.waitForSelector(".fix-photos li", { timeout: 30000 });
check("a link that cannot be fetched is reported", (await text(".fix-photos li")).includes("Yan Linked"));
await shot("photo-links");

// ---- a contact stored as vCard 4.0 is converted with the button
const convert = await p.evaluateHandle(() =>
  [...document.querySelectorAll(".fix-photos")].find((x) => x.textContent!.includes("vCard 4.0"))?.querySelector(".btn"));
check("the newer format is offered for conversion", !!convert.asElement());
await convert.asElement()!.click();
await sleep(1200);
check("converted, and no longer offered", (await text("#toasts")).includes("1 contact converted") && !(await text(".main")).includes("vCard 4.0"), await text("#toasts"));

// ---- "this is me": the account's picture comes from a contact
await p.goto(`${BASE}/#/settings/account`);
await sleep(500);
await clickText(".btn", "Choose a contact");
await p.waitForSelector(".pick-row");
await p.type("dialog[open] input[type=search]", "zed");
await sleep(200);
check("the picker searches", (await p.$$(".pick-row")).length === 1);
await p.click(".pick-row");
await p.waitForSelector(".me-row");
check("the chosen contact is shown in the profile", (await text(".me-row")).includes("Zed"));
check("its photo is the account picture", !!(await p.$(".topbar .account img")));
await shot("profile");
await clickText(".me-row a", "Open contact");
await p.waitForSelector(".hero");
check("the contact is marked as you", (await text(".hero h1")).includes("You"));
await p.click('.detail-head .icon-btn[title="More"]');
await sleep(200);
await clickText(".menu-item", "This is not me");
await sleep(700);
check("the mark can be removed", !(await p.$(".topbar .account img")) && !(await text(".hero h1")).includes("You"));

// ---- accounts
await p.goto(`${BASE}/#/settings/people`);
await p.waitForSelector(".table");
await clickText(".btn", "Add an account");
await p.waitForSelector("dialog[open] form");
const fill = async (values: string[]) => {
  const inputs = await p.$$("dialog[open] form input.input");
  for (let i = 0; i < values.length; i++) await inputs[i].type(values[i]);
};
await fill(["guest", "guest-password-123", "demo-password-123"]);
await clickText("dialog[open] .btn", "Add account");
await sleep(1200);
check("an account is added", (await text(".table")).includes("guest"), await text(".table"));
await shot("accounts");
await clickText(".table .btn", "Delete");
await p.waitForSelector("dialog[open] form");
await fill(["guest", "demo-password-123"]);
await clickText("dialog[open] .btn", "Delete account");
await sleep(2500);
check("and deleted again, with a backup first", !(await text(".table")).includes("guest") && (await text("#toasts")).includes("before-account-delete"), await text("#toasts"));

// ---- server tab
await p.goto(`${BASE}/#/settings/server`);
await p.waitForSelector(".gauge");
check("gauges show limits", (await p.$$(".gauge")).length >= 2 && (await text(".gauge")).includes("%"));
check("libraries are listed", (await text(".settings-body")).includes("axum"));
await shot("server");

// ---- invisible junk characters are found and cleaned with the button
await p.goto(`${BASE}/#/merge`);
await p.waitForSelector(".fix-photos");
const clean = await p.evaluateHandle(() =>
  [...document.querySelectorAll(".fix-photos")].find((x) => x.textContent!.includes("invisible junk"))?.querySelector(".btn"));
check("junk characters are offered for cleaning", !!clean.asElement());
await clean.asElement()!.click();
await sleep(1200);
check("cleaned, and no longer offered", (await text("#toasts")).includes("1 contact cleaned") && !(await text(".main")).includes("invisible junk"), await text("#toasts"));
await p.goto(`${BASE}/#/`);
await p.waitForSelector(".row[data-id]");
await p.type(".search-input", "wes junk");
await sleep(300);
check("the cleaned contact is found by its name", (await p.$$(".row[data-id]")).length === 1);
await p.click(".search-input", { clickCount: 3 });
await p.keyboard.press("Backspace");

// ---- phone width
await p.setViewport({ width: 400, height: 820 });
await p.goto(`${BASE}/#/new`);
await p.waitForSelector(".editor");
await sleep(300);
await shot("mobile-editor");
await p.goto(`${BASE}/#/`);
await sleep(400);
await p.click(".nav-toggle");
await sleep(400);
await shot("mobile-nav");
await p.click(".scrim");
await sleep(300);
await shot("mobile-list");

console.log(failed ? `${failed} FAILED` : "ALL OK");
await browser.close();
if (failed) Deno.exit(1);
