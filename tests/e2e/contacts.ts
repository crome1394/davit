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

console.log(failed ? `${failed} FAILED` : "ALL OK");
await browser.close();
if (failed) Deno.exit(1);
