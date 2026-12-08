// Rewrites docs/screenshots/ from the made-up people in demo.vcf.
import puppeteer from "npm:puppeteer-core@23.11.1";

const BASE = Deno.env.get("DAVIT_URL") ?? "http://127.0.0.1:3941";
const OUT = "docs/screenshots";
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const browser = await puppeteer.launch({
  executablePath: Deno.env.get("CHROME") ?? "/usr/bin/google-chrome-stable",
  headless: true,
  args: ["--no-sandbox"],
});
const p = await browser.newPage();
await p.setViewport({ width: 1280, height: 800, deviceScaleFactor: 2 });
await p.goto(BASE, { waitUntil: "load" });
await p.waitForSelector(".login-card");
await p.type("input[name=username]", "demo");
await p.type("input[name=password]", "demo-password-123");
await p.keyboard.press("Enter");
await p.waitForSelector(".row[data-id]");
await sleep(500);
await p.screenshot({ path: `${OUT}/contacts.png` });

const open = async (name: string) => {
  await p.goto(`${BASE}/#/`);
  await p.waitForSelector(".row[data-id]");
  await p.evaluate((name) => {
    const rows = [...document.querySelectorAll(".row[data-id]")] as HTMLElement[];
    rows.find((r) => r.textContent!.includes(name))!.click();
  }, name);
  await p.waitForSelector(".hero");
  await sleep(400);
};
await open("Ada Lovelace");
await p.screenshot({ path: `${OUT}/contact.png` });
await p.evaluate(() => (document.querySelector(".detail-head .btn.primary") as HTMLElement).click());
await p.waitForSelector(".editor");
await sleep(400);
await p.screenshot({ path: `${OUT}/editor.png` });
await p.goto(`${BASE}/#/merge`);
await sleep(700);
await p.screenshot({ path: `${OUT}/merge.png` });
await p.goto(`${BASE}/#/settings/sync`);
await sleep(700);
await p.screenshot({ path: `${OUT}/sync.png` });

// The list narrowed by a label and a field filter.
await p.goto(`${BASE}/#/`);
await p.waitForSelector(".filterbar");
await p.click('.filter-btn[title="Filter by label"]');
await p.waitForSelector(".filter-menu");
await p.evaluate(() => {
  const row = [...document.querySelectorAll(".filter-check")].find((r) => r.textContent!.trim() === "Work")!;
  (row.querySelector("input") as HTMLInputElement).click();
});
await p.keyboard.press("Escape");
await p.click('.filter-btn[title="Filter by any field"]');
await p.waitForSelector(".filter-form");
await p.select('.filter-form select[aria-label="Field"]', "email");
await p.type('.filter-form input[aria-label="Text"]', "example.org");
await sleep(300);
await p.screenshot({ path: `${OUT}/filters.png` });
await p.evaluate(() => (document.querySelector(".filter-form button[type=submit]") as HTMLElement).click());
await sleep(300);
await p.evaluate(() => [...document.querySelectorAll<HTMLElement>(".filterbar .btn")].find((b) => b.textContent!.includes("Clear filters"))!.click());
await sleep(300);

// Choosing the list's columns.
await p.click('.row.cols .icon-btn[title="Choose columns"]');
await p.waitForSelector("dialog[open] .col-pick-row");
await sleep(300);
await p.screenshot({ path: `${OUT}/columns.png` });
await p.keyboard.press("Escape");
await sleep(200);

await p.evaluate(() => localStorage.setItem("davit.theme", "dark"));
await p.setViewport({ width: 390, height: 780, deviceScaleFactor: 2 });
await p.goto(`${BASE}/#/`);
await p.reload();
await p.waitForSelector(".row[data-id]");
await sleep(400);
await p.screenshot({ path: `${OUT}/phone-dark.png` });
await browser.close();
console.log("screenshots written to", OUT);
