// The calendar: month, week, day and schedule views, the sidebar with the
// mini month and the list of calendars, event cards, quick create, and
// moving or resizing events by dragging.
//
// The server works out every occurrence in the browser's time zone, so
// the page only ever handles plain clock readings: "2026-03-14T09:30" for
// a time, "2026-03-14" for a day.

import { api, get, post, put, del } from './api.js';
import { h, add, clear, icon, iconButton, button, menu, closeMenu, dialog, toast, showError, confirmDialog, clockText } from './dom.js';
import { go, setting } from './app.js';
import { themeOf, THEME_ICON, scene, celebrate } from './themes.js';

export const TZ = Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC';

// ------------------------------------------------------------- dates

const pad = (n) => String(n).padStart(2, '0');
export const ymd = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
export const parseDay = (s) => { const [y, m, d] = s.slice(0, 10).split('-').map(Number); return new Date(y, m - 1, d); };
export const parseLocal = (s) => (s.length > 10 ? new Date(+s.slice(0, 4), +s.slice(5, 7) - 1, +s.slice(8, 10), +s.slice(11, 13), +s.slice(14, 16)) : parseDay(s));
export const fmtLocal = (d) => `${ymd(d)}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
export const addDays = (d, n) => { const x = new Date(d); x.setDate(x.getDate() + n); return x; };
const addMinutes = (d, n) => { const x = new Date(d); x.setMinutes(x.getMinutes() + n); return x; };
const minutesOf = (d) => d.getHours() * 60 + d.getMinutes();
const dayDiff = (a, b) => Math.round((parseDay(ymd(b)) - parseDay(ymd(a))) / 86400000);

// From Settings → Calendar.
export const prefs = {
  weekStart: () => Number(setting('weekStart', 0)),
  length: () => Number(setting('eventLength', 60)),
  reminder: () => Number(setting('reminder', 10)),
  allDayReminder: () => Number(setting('allDayReminder', -1)),
  // Working hours as minutes after midnight, and the working weekdays.
  work: () => {
    if (setting('workHours', true) === false) return null;
    const mins = (t, fallback) => { const m = /^(\d{1,2}):(\d{2})$/.exec(t || ''); return m ? Number(m[1]) * 60 + Number(m[2]) : fallback; };
    const start = mins(setting('workStart', '09:00'), 540);
    const end = mins(setting('workEnd', '17:00'), 1020);
    return end > start ? { start, end, days: setting('workDays', [1, 2, 3, 4, 5]) } : null;
  },
  pictures: () => setting('pictures', true) !== false,
};
const startOfWeek = (d) => addDays(parseDay(ymd(d)), -((d.getDay() - prefs.weekStart() + 7) % 7));

// Follows Settings → Appearance → Time format.
export function timeLabel(d, { short = false } = {}) {
  return clockText(d.getHours(), d.getMinutes(), { short });
}
const dayName = (d, style = 'short') => d.toLocaleDateString(undefined, { weekday: style });
const monthTitle = (d) => d.toLocaleDateString(undefined, { month: 'long', year: 'numeric' });
export const longDay = (d) => d.toLocaleDateString(undefined, { weekday: 'long', month: 'long', day: 'numeric' });

// -------------------------------------------------------------- state

const VIEWS = ['day', 'week', 'month', 'agenda'];
export const cal = {
  calendars: [],
  view: localStorage.getItem('davit.cal.view') || (innerWidth < 760 ? 'agenda' : 'week'),
  date: parseDay(ymd(new Date())),
  items: [],
  subs: [],
  agendaDays: 30,
  hidden: new Set(JSON.parse(localStorage.getItem('davit.cal.hidden') || '[]')),
};
let mainEl = null;
let sideEl = null;
let nowTimer = null;

export const PALETTE = [
  ['#0F766E', 'Teal'], ['#D50000', 'Tomato'], ['#E67C73', 'Flamingo'], ['#F4511E', 'Tangerine'], ['#F6BF26', 'Banana'],
  ['#33B679', 'Sage'], ['#0B8043', 'Basil'], ['#039BE5', 'Peacock'], ['#3F51B5', 'Blueberry'], ['#7986CB', 'Lavender'],
  ['#8E24AA', 'Grape'], ['#616161', 'Graphite'],
];
const BIRTHDAY_COLOR = '#33B679';

// Colours for single events. RFC 7986 names them with CSS colour names,
// which phones understand, so these are the names nearest to the palette.
export const EVENT_COLORS = [
  ['tomato', 'Tomato'], ['lightcoral', 'Flamingo'], ['orangered', 'Tangerine'], ['goldenrod', 'Banana'],
  ['mediumseagreen', 'Sage'], ['forestgreen', 'Basil'], ['deepskyblue', 'Peacock'], ['royalblue', 'Blueberry'],
  ['mediumpurple', 'Lavender'], ['darkorchid', 'Grape'], ['dimgray', 'Graphite'], ['teal', 'Teal'],
];

// Any CSS colour as #rrggbb, so the text on it can be chosen.
const probe = document.createElement('canvas').getContext('2d');
export function hexOf(color) {
  probe.fillStyle = '#000000';
  probe.fillStyle = color;
  return probe.fillStyle.startsWith('#') ? probe.fillStyle : '#0f766e';
}

export const colorOf = (calendar) => (calendar && calendar.color ? calendar.color.slice(0, 7) : PALETTE[0][0]);

// Dark or light text, whichever reads better on `hex`.
function inkFor(hex) {
  const n = parseInt(hex.slice(1, 7), 16);
  const [r, g, b] = [n >> 16, (n >> 8) & 255, n & 255].map((c) => { const v = c / 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.4 ? '#1f2421' : '#ffffff';
}

function saveHidden() {
  try { localStorage.setItem('davit.cal.hidden', JSON.stringify([...cal.hidden])); } catch { /* per device only */ }
}

export async function loadCalendars() {
  const [own, subs] = await Promise.all([get('/calendars'), get('/subscriptions')]);
  cal.calendars = own.calendars;
  cal.subs = subs.subscriptions;
  return cal.calendars;
}

// The first load, which the page and the sidebar may both be waiting for.
let firstLoad = null;
async function ensureCalendars() {
  if (cal.calendars.length) return;
  firstLoad ??= loadCalendars().finally(() => { firstLoad = null; });
  await firstLoad;
}

// The days a view shows: [first, day after last).
function range(view = cal.view, date = cal.date) {
  if (view === 'month') {
    const first = startOfWeek(new Date(date.getFullYear(), date.getMonth(), 1));
    return [first, addDays(first, 42)];
  }
  if (view === 'week') { const first = startOfWeek(date); return [first, addDays(first, 7)]; }
  if (view === 'agenda') return [parseDay(ymd(date)), addDays(date, cal.agendaDays)];
  return [parseDay(ymd(date)), addDays(date, 1)];
}

async function loadItems() {
  const [from, to] = range();
  const data = await get(`/events?from=${ymd(from)}&to=${ymd(to)}&tz=${encodeURIComponent(TZ)}`);
  const byId = new Map(cal.calendars.map((c) => [c.id, c]));
  const subs = new Map(cal.subs.map((s) => [s.id, s]));
  const items = data.events.map((e) => {
    if (e.subId) {
      const feed = subs.get(e.subId) || { name: 'Subscribed calendar', color: '' };
      return {
        ...e, kind: 'subscribed', key: `s${e.id}|${e.at || ''}`, calendar: feed, calId: `s${e.subId}`, color: colorOf(feed), ownColor: '',
        s: parseLocal(e.start), e: e.allDay ? addDays(parseDay(e.end), 1) : parseLocal(e.end),
      };
    }
    const calendar = byId.get(e.calId);
    const color = e.color && CSS.supports('color', e.color) ? hexOf(e.color) : colorOf(calendar);
    return {
      ...e, kind: 'event', key: `${e.id}|${e.at || ''}`, calendar, color, ownColor: e.color || '',
      s: parseLocal(e.start), e: e.allDay ? addDays(parseDay(e.end), 1) : parseLocal(e.end),
    };
  });
  for (const d of data.dates) {
    const title = d.kind === 'birthday' ? `${d.name}'s birthday` : `${d.name}'s anniversary`;
    items.push({
      ...d, title, key: `${d.kind}|${d.contactId}|${d.date}`, allDay: true, color: BIRTHDAY_COLOR,
      s: parseDay(d.date), e: addDays(parseDay(d.date), 1), calId: 'birthdays',
    });
  }
  for (const it of items) it.theme = themeOf(it);
  cal.items = items.filter((it) => !cal.hidden.has(it.calId));
  cal.items.sort((a, b) => a.s - b.s || (b.e - b.s) - (a.e - a.s) || a.title.localeCompare(b.title));
}

// ------------------------------------------------------------- routing

export function parseCalendarRoute(parts) {
  if (parts[1] === 'new') return { name: 'cal-edit', id: null, start: parts[2] || '' };
  if (parts[1] === 'edit') return { name: 'cal-edit', id: Number(parts[2]), at: parts[3] || '' };
  const view = VIEWS.includes(parts[1]) ? parts[1] : null;
  return { name: 'calendar', view, date: /^\d{4}-\d{2}-\d{2}$/.test(parts[2] || '') ? parts[2] : null };
}

const hashFor = (view = cal.view, date = cal.date) => `#/calendar/${view}/${ymd(date)}`;
export const calendarHome = () => sessionStorage.getItem('davit.cal.back') || hashFor();

export function goTo(view, date) {
  go(hashFor(view, date));
}

// ------------------------------------------------------------ the page

export async function showCalendar(main, route) {
  mainEl = main;
  if (route.view) cal.view = route.view;
  if (route.date) cal.date = parseDay(route.date);
  try { localStorage.setItem('davit.cal.view', cal.view); } catch { /* per device only */ }
  sessionStorage.setItem('davit.cal.back', hashFor());
  main.className = `main calendar-view v-${cal.view}`;
  document.title = 'Calendar · Davit';
  try {
    await ensureCalendars();
    await loadItems();
  } catch (e) { showError(e); }
  render();
  if (sideEl) renderCalendarSide(sideEl);
  const today = ymd(new Date());
  const birthdayToday = cal.items.find((it) => it.kind === 'birthday' && ymd(it.s) === today);
  if (prefs.pictures() && birthdayToday && range()[0] <= new Date() && new Date() < range()[1]) celebrate(`bday-${birthdayToday.contactId}`);
}

export async function refreshCalendar() {
  if (!mainEl || !mainEl.classList.contains('calendar-view')) { try { await loadCalendars(); } catch { /* shown where it is used */ } return; }
  const scroll = mainEl.querySelector('.tg-scroll');
  const top = scroll ? scroll.scrollTop : null;
  try { await loadCalendars(); await loadItems(); } catch { return; }
  render();
  const again = mainEl.querySelector('.tg-scroll');
  if (again && top !== null) again.scrollTop = top;
  if (sideEl) renderCalendarSide(sideEl);
}

function title() {
  const [from, to] = range();
  if (cal.view === 'month') return monthTitle(cal.date);
  if (cal.view === 'day') return cal.date.toLocaleDateString(undefined, { month: 'long', day: 'numeric', year: 'numeric' });
  const last = addDays(to, -1);
  if (from.getMonth() === last.getMonth()) return monthTitle(from);
  const opts = { month: 'short' };
  if (from.getFullYear() !== last.getFullYear()) opts.year = 'numeric';
  return `${from.toLocaleDateString(undefined, opts)} – ${last.toLocaleDateString(undefined, { month: 'short', year: 'numeric' })}`;
}

function step(n) {
  const d = cal.date;
  const next = cal.view === 'month' ? new Date(d.getFullYear(), d.getMonth() + n, 1)
    : cal.view === 'week' ? addDays(d, 7 * n)
      : cal.view === 'agenda' ? addDays(d, cal.agendaDays * n)
        : addDays(d, n);
  goTo(cal.view, next);
}

function header() {
  const viewNames = { day: 'Day', week: 'Week', month: 'Month', agenda: 'Schedule' };
  const pick = h('button', { type: 'button', class: 'btn view-pick', 'aria-haspopup': 'menu' }, viewNames[cal.view], icon('down'));
  pick.onclick = () => menu(pick, VIEWS.map((v) => ({ label: `${viewNames[v]}  (${v[0].toUpperCase()})`, checked: v === cal.view, run: () => goTo(v, cal.date) })));
  return h('div', { class: 'cal-head' },
    button('Today', () => goTo(cal.view, new Date()), { kind: 'today' }),
    iconButton('left', 'Previous', () => step(-1)),
    iconButton('right', 'Next', () => step(1)),
    h('h1', {}, title()),
    h('span', { class: 'grow' }),
    iconButton('sync', 'Refresh', () => refreshCalendar()),
    pick);
}

function render() {
  if (!mainEl) return;
  clearInterval(nowTimer);
  closePopover();
  const body = cal.view === 'month' ? monthView() : cal.view === 'agenda' ? agendaView() : timeGrid(cal.view === 'day' ? 1 : 7);
  add(clear(mainEl), header(), body);
  if (cal.view === 'month') requestAnimationFrame(() => mainEl.querySelectorAll('.mrow').forEach(fitRow));
  if (cal.view === 'day' || cal.view === 'week') {
    const scroll = mainEl.querySelector('.tg-scroll');
    const now = new Date();
    const showsToday = range()[0] <= now && now < range()[1];
    scroll.scrollTop = Math.max(0, ((showsToday ? minutesOf(now) - 90 : 7 * 60) * HOUR) / 60 - 12);
    nowTimer = setInterval(placeNowLine, 60000);
  }
}

// ---------------------------------------------------------- event chips

function chip(it, { timed = false } = {}) {
  const past = it.e < new Date();
  const el = h('button', {
    type: 'button', class: `chip-ev${it.allDay || !timed ? ' bar' : ' dot'}${past ? ' past' : ''}${it.status === 'cancelled' ? ' cancelled' : ''}${it.status === 'tentative' ? ' tentative' : ''}${it.theme ? ` t-${it.theme}` : ''}`,
    'data-key': it.key,
  });
  if (it.allDay || !timed) { el.style.background = it.color; el.style.color = inkFor(it.color); } else { el.style.setProperty('--dot', it.color); }
  const ic = THEME_ICON[it.theme];
  add(el,
    timed && !it.allDay ? h('span', { class: 'dotmark' }) : null,
    ic ? icon(ic, 'theme-ic') : null,
    timed && !it.allDay ? h('span', { class: 'when' }, timeLabel(it.s, { short: true })) : null,
    h('span', { class: 'what' }, it.title || '(No title)'));
  el.addEventListener('click', (ev) => { ev.stopPropagation(); openCard(it, el); });
  el.addEventListener('contextmenu', (ev) => eventMenu(ev, it));
  return el;
}

// Lanes: each item gets the lowest row free on every day it covers.
function lanes(list, first, days) {
  const rows = [];
  return list.map((it) => {
    const c0 = Math.max(0, dayDiff(first, it.s));
    const lastDay = it.allDay || it.e - it.s >= 86400000 ? addDays(it.e, it.allDay ? -1 : 0) : it.s;
    const c1 = Math.min(days - 1, dayDiff(first, it.e > it.s && !it.allDay && minutesOf(it.e) === 0 ? addMinutes(it.e, -1) : lastDay));
    let lane = 0;
    while (rows[lane] && rows[lane].slice(c0, c1 + 1).some(Boolean)) lane++;
    rows[lane] = rows[lane] || Array(days).fill(false);
    for (let c = c0; c <= c1; c++) rows[lane][c] = true;
    return { it, c0, c1: Math.max(c0, c1), lane, cut: [dayDiff(first, it.s) < 0, dayDiff(first, addDays(it.e, -1)) > days - 1] };
  });
}

// ------------------------------------------------------------ month view

const LANE = 22;
const DAY_HEAD = 26;

function monthView() {
  const [first] = range();
  const grid = h('div', { class: 'month' });
  add(grid, h('div', { class: 'mhead' }, Array.from({ length: 7 }, (_, i) => h('div', {}, dayName(addDays(first, i))))));
  const rows = h('div', { class: 'mrows' });
  const today = ymd(new Date());
  for (let w = 0; w < 6; w++) {
    const ws = addDays(first, w * 7);
    const row = h('div', { class: 'mrow' });
    for (let c = 0; c < 7; c++) {
      const d = addDays(ws, c);
      const cell = h('div', { class: `mday${d.getMonth() !== cal.date.getMonth() ? ' outside' : ''}${ymd(d) === today ? ' today' : ''}`, 'data-day': ymd(d) },
        h('button', { type: 'button', class: 'dnum', onclick: (ev) => { ev.stopPropagation(); goTo('day', d); } }, d.getDate() === 1 ? d.toLocaleDateString(undefined, { month: 'short', day: 'numeric' }) : String(d.getDate())));
      cell.addEventListener('click', (ev) => quickCreate(ev, { allDay: true, start: d }));
      add(row, cell);
    }
    const inWeek = cal.items.filter((it) => it.s < addDays(ws, 7) && (it.e > ws || (it.e.getTime() === it.s.getTime() && it.s >= ws)));
    const bars = inWeek.filter((it) => it.allDay || it.e - it.s >= 86400000);
    const timed = inWeek.filter((it) => !bars.includes(it));
    row.placed = lanes([...bars, ...timed], ws, 7);
    for (const p of row.placed) {
      const el = chip(p.it, { timed: !bars.includes(p.it) });
      el.classList.add('placed');
      if (p.cut[0]) el.classList.add('cut-l');
      if (p.cut[1]) el.classList.add('cut-r');
      el.style.left = `calc(${(p.c0 * 100) / 7}% + 3px)`;
      el.style.width = `calc(${((p.c1 - p.c0 + 1) * 100) / 7}% - 6px)`;
      el.style.top = `${DAY_HEAD + p.lane * LANE}px`;
      p.el = el;
      draggable(el, p.it, 'month');
      add(row, el);
    }
    row.ws = ws;
    add(rows, row);
  }
  add(grid, rows);
  return grid;
}

// Hides what does not fit in a week's row and offers "N more".
function fitRow(row) {
  row.querySelectorAll('.more').forEach((m) => m.remove());
  const room = Math.max(1, Math.floor((row.clientHeight - DAY_HEAD - 2) / LANE));
  const need = Array(7).fill(0);
  for (const p of row.placed) for (let c = p.c0; c <= p.c1; c++) need[c] = Math.max(need[c], p.lane + 1);
  const limit = need.map((n) => (n > room ? room - 1 : room));
  const hidden = Array(7).fill(0);
  for (const p of row.placed) {
    let hide = false;
    for (let c = p.c0; c <= p.c1; c++) if (p.lane >= limit[c]) hide = true;
    p.el.hidden = hide;
    if (hide) for (let c = p.c0; c <= p.c1; c++) hidden[c]++;
  }
  hidden.forEach((n, c) => {
    if (!n) return;
    const day = addDays(row.ws, c);
    const more = h('button', { type: 'button', class: 'more', onclick: (ev) => { ev.stopPropagation(); dayList(day, more); } }, `${n} more`);
    more.style.left = `calc(${(c * 100) / 7}% + 3px)`;
    more.style.width = `calc(${100 / 7}% - 6px)`;
    more.style.top = `${DAY_HEAD + limit[c] * LANE}px`;
    add(row, more);
  });
}
new ResizeObserver(() => mainEl && mainEl.querySelectorAll('.mrow').forEach(fitRow)).observe(document.documentElement);

function dayList(day, anchor) {
  const items = cal.items.filter((it) => it.s < addDays(day, 1) && (it.e > day || it.s >= day));
  popover(anchor, h('div', { class: 'daylist' },
    h('div', { class: 'daylist-head' }, h('span', {}, dayName(day)), h('button', { type: 'button', class: 'big-day', onclick: () => goTo('day', day) }, String(day.getDate()))),
    items.map((it) => chip(it, { timed: !it.allDay }))));
}

// ------------------------------------------------------ day and week grid

const HOUR = 48;

function timeGrid(days) {
  const [first] = range();
  const today = ymd(new Date());
  const cols = Array.from({ length: days }, (_, i) => addDays(first, i));
  const wrap = h('div', { class: `tgrid d${days}` });
  add(wrap, h('div', { class: 'tg-head' }, h('div', { class: 'gutter tz-label', title: TZ }, shortZone()),
    cols.map((d) => h('div', { class: `tg-day${ymd(d) === today ? ' today' : ''}` },
      h('span', { class: 'wd' }, dayName(d)),
      h('button', { type: 'button', class: 'big-day', onclick: () => goTo('day', d) }, String(d.getDate())))))) ;

  // All-day events and those of several days, on top.
  const end = addDays(first, days);
  const top = cal.items.filter((it) => (it.allDay || it.e - it.s >= 86400000) && it.s < end && it.e > first);
  const placed = lanes(top, first, days);
  const allday = h('div', { class: 'tg-allday' }, h('div', { class: 'gutter' }));
  const lanesBox = h('div', { class: 'ad-lanes' });
  cols.forEach((d) => {
    const cell = h('div', { class: 'ad-cell', 'data-day': ymd(d) });
    cell.addEventListener('click', (ev) => quickCreate(ev, { allDay: true, start: d }));
    add(lanesBox, cell);
  });
  for (const p of placed) {
    const el = chip(p.it);
    el.classList.add('placed');
    if (p.cut[0]) el.classList.add('cut-l');
    if (p.cut[1]) el.classList.add('cut-r');
    el.style.left = `calc(${(p.c0 * 100) / days}% + 2px)`;
    el.style.width = `calc(${((p.c1 - p.c0 + 1) * 100) / days}% - 4px)`;
    el.style.top = `${2 + p.lane * LANE}px`;
    if (p.it.kind === 'event') draggable(el, p.it, 'allday');
    add(lanesBox, el);
  }
  lanesBox.style.height = `${Math.max(1, ...placed.map((p) => p.lane + 1)) * LANE + 6}px`;
  add(allday, lanesBox);
  add(wrap, allday);

  const scroll = h('div', { class: 'tg-scroll' });
  const body = h('div', { class: 'tg-body' });
  body.style.height = `${24 * HOUR}px`;
  const hours = h('div', { class: 'gutter hours' });
  for (let i = 1; i < 24; i++) {
    const label = h('span', {}, timeLabel(new Date(2000, 0, 1, i), { short: true }));
    label.style.top = `${i * HOUR}px`;
    add(hours, label);
  }
  add(body, hours);
  cols.forEach((d) => {
    const col = h('div', { class: `tg-col${ymd(d) === today ? ' today' : ''}`, 'data-day': ymd(d) });
    selectable(col, d);
    // Outside working hours: shaded, but clicks pass through, so an event
    // can be made there as anywhere.
    const work = prefs.work();
    if (work) {
      const off = (from, to) => {
        const band = h('div', { class: 'off-hours', 'aria-hidden': 'true' });
        band.style.top = `${(from * HOUR) / 60}px`;
        band.style.height = `${((to - from) * HOUR) / 60}px`;
        return band;
      };
      if (!work.days.includes(d.getDay())) add(col, off(0, 1440));
      else add(col, off(0, work.start), off(work.end, 1440));
    }
    const dayStart = d, dayEnd = addDays(d, 1);
    const todays = cal.items.filter((it) => !it.allDay && it.e - it.s < 86400000 && it.s < dayEnd && (it.e > dayStart || (it.e.getTime() === it.s.getTime() && it.s >= dayStart)));
    for (const { it, left, width } of columns(todays, dayStart)) {
      const from = Math.max(0, (it.s - dayStart) / 60000);
      const to = Math.min(24 * 60, (it.e - dayStart) / 60000);
      const el = h('button', { type: 'button', class: `tg-ev${it.e < new Date() ? ' past' : ''}${it.status === 'cancelled' ? ' cancelled' : ''}${it.status === 'tentative' ? ' tentative' : ''}${it.theme ? ` t-${it.theme}` : ''}`, 'data-key': it.key });
      el.style.top = `${(from * HOUR) / 60}px`;
      el.style.height = `${Math.max(18, ((to - from) * HOUR) / 60 - 2)}px`;
      el.style.left = `${left * 100}%`;
      el.style.width = `calc(${width * 100}% - 4px)`;
      el.style.background = it.color;
      el.style.color = inkFor(it.color);
      const short = to - from < 45;
      if (short) el.classList.add('short');
      const ic = THEME_ICON[it.theme];
      add(el, h('span', { class: 'what' }, ic ? icon(ic, 'theme-ic') : null, it.title || '(No title)', short ? h('span', { class: 'when' }, `, ${timeLabel(it.s, { short: true })}`) : null),
        short ? null : h('span', { class: 'when' }, `${timeLabel(it.s, { short: true })} – ${timeLabel(it.e, { short: true })}`),
        !short && it.location ? h('span', { class: 'where' }, it.location) : null,
        h('span', { class: 'grip' }));
      el.addEventListener('click', (ev) => { ev.stopPropagation(); if (!el.dragged) openCard(it, el); });
      el.addEventListener('contextmenu', (ev) => eventMenu(ev, it));
      draggable(el, it, 'grid');
      add(col, el);
    }
    add(body, col);
  });
  add(body, h('div', { class: 'now-across', hidden: true }), h('div', { class: 'now-line', hidden: true }));
  add(scroll, body);
  add(wrap, scroll);
  requestAnimationFrame(placeNowLine);
  return wrap;
}

function shortZone() {
  const part = new Intl.DateTimeFormat(undefined, { timeZoneName: 'short' }).formatToParts(new Date()).find((p) => p.type === 'timeZoneName');
  return part ? part.value : '';
}

// Side by side where events overlap: each cluster of overlapping events
// shares the column's width.
function columns(list, dayStart) {
  const out = [];
  const sorted = [...list].sort((a, b) => a.s - b.s || b.e - a.e);
  let cluster = [], clusterEnd = 0;
  const flush = () => {
    const cols = [];
    for (const it of cluster) {
      let c = cols.findIndex((end) => end <= it.s.getTime());
      if (c < 0) { c = cols.length; cols.push(0); }
      cols[c] = Math.max(it.e.getTime(), it.s.getTime() + 15 * 60000);
      it._col = c;
    }
    for (const it of cluster) out.push({ it, left: it._col / cols.length, width: 1 / cols.length });
    cluster = [];
  };
  for (const it of sorted) {
    const begins = Math.max(it.s.getTime(), dayStart.getTime());
    if (cluster.length && begins >= clusterEnd) flush();
    cluster.push(it);
    clusterEnd = Math.max(clusterEnd, it.e.getTime(), it.s.getTime() + 15 * 60000);
  }
  if (cluster.length) flush();
  return out;
}

// The time now: a faint line across the days shown, and a strong one with
// a dot across today.
function placeNowLine() {
  if (!mainEl) return;
  const line = mainEl.querySelector('.now-line');
  const across = mainEl.querySelector('.now-across');
  const col = mainEl.querySelector('.tg-col.today');
  if (!line || !col) {
    if (line) line.hidden = true;
    if (across) across.hidden = true;
    return;
  }
  const top = `${(minutesOf(new Date()) * HOUR) / 60}px`;
  const cols = mainEl.querySelectorAll('.tg-col');
  const first = cols[0], last = cols[cols.length - 1];
  across.hidden = cols.length < 2;
  across.style.top = top;
  across.style.left = `${first.offsetLeft}px`;
  across.style.width = `${last.offsetLeft + last.offsetWidth - first.offsetLeft}px`;
  line.hidden = false;
  line.style.top = top;
  line.style.left = `${col.offsetLeft}px`;
  line.style.width = `${col.offsetWidth}px`;
}

// ----------------------------------------------------------- schedule

function agendaView() {
  const [from, to] = range();
  const list = h('div', { class: 'agenda' });
  const today = ymd(new Date());
  let any = false;
  for (let d = from; d < to; d = addDays(d, 1)) {
    const items = cal.items.filter((it) => it.s < addDays(d, 1) && (it.e > d || (it.e.getTime() === it.s.getTime() && it.s >= d)));
    if (!items.length && ymd(d) !== today) continue;
    any = true;
    const rows = items.length ? items.map((it) => {
      const row = h('button', { type: 'button', class: `ag-row${it.e < new Date() ? ' past' : ''}${it.theme ? ` t-${it.theme}` : ''}` },
        h('span', { class: 'ag-dot' }),
        h('span', { class: 'ag-when' }, it.allDay ? 'All day' : `${timeLabel(it.s < d ? d : it.s, { short: true })} – ${timeLabel(it.e > addDays(d, 1) ? addDays(d, 1) : it.e, { short: true })}`),
        h('span', { class: 'ag-what' }, THEME_ICON[it.theme] ? icon(THEME_ICON[it.theme], 'theme-ic') : null, it.title || '(No title)', it.location ? h('span', { class: 'where' }, it.location) : null));
      row.querySelector('.ag-dot').style.background = it.color;
      row.addEventListener('click', () => openCard(it, row));
      row.addEventListener('contextmenu', (ev) => eventMenu(ev, it));
      return row;
    }) : [h('p', { class: 'ag-none' }, 'Nothing planned')];
    add(list, h('section', { class: `ag-day${ymd(d) === today ? ' today' : ''}` },
      h('button', { type: 'button', class: 'ag-date', onclick: () => goTo('day', d) }, h('span', { class: 'big-day' }, String(d.getDate())), h('span', {}, d.toLocaleDateString(undefined, { month: 'short', weekday: 'short' }))),
      h('div', { class: 'ag-items' }, rows)));
  }
  if (!any) add(list, h('p', { class: 'ag-none' }, 'Nothing planned in these days.'));
  if (cal.agendaDays < 360) {
    add(list, h('div', { class: 'ag-more' }, button('Show more', async () => { cal.agendaDays += 60; await loadItems(); render(); })));
  }
  return list;
}

// ------------------------------------------------------------- popovers

let pop = null;

export function closePopover() {
  if (pop) pop.remove();
  pop = null;
}

function popover(anchor, content, { wide = false } = {}) {
  closePopover();
  closeMenu();
  pop = h('div', { class: `popover${wide ? ' wide' : ''}`, role: 'dialog' }, content);
  add(document.body, pop);
  const r = anchor.getBoundingClientRect ? anchor.getBoundingClientRect() : anchor;
  const w = pop.offsetWidth, ht = pop.offsetHeight;
  let left = r.right + 8;
  if (left + w > innerWidth - 8) left = r.left - w - 8;
  if (left < 8) left = Math.max(8, Math.min(innerWidth - w - 8, r.left));
  let top = Math.min(r.top, innerHeight - ht - 8);
  if (innerWidth < 600) { left = 8; top = Math.max(8, innerHeight - ht - 8); }
  pop.style.left = `${left}px`;
  pop.style.top = `${Math.max(8, top)}px`;
  const focus = pop.querySelector('input, [autofocus]');
  if (focus) focus.focus();
  return pop;
}
document.addEventListener('mousedown', (ev) => {
  if (pop && !pop.contains(ev.target) && !ev.target.closest('.menu, dialog')) closePopover();
});
document.addEventListener('keydown', (ev) => { if (ev.key === 'Escape' && pop) { closePopover(); ev.stopPropagation(); } }, true);

export function describeRepeat(r, start) {
  if (!r) return '';
  if (r.custom) return 'Repeats (custom rule)';
  const every = r.interval > 1 ? `Every ${r.interval} ${{ daily: 'days', weekly: 'weeks', monthly: 'months', yearly: 'years' }[r.freq]}` : { daily: 'Daily', weekly: 'Weekly', monthly: 'Monthly', yearly: 'Annually' }[r.freq];
  let on = '';
  const names = { MO: 'Monday', TU: 'Tuesday', WE: 'Wednesday', TH: 'Thursday', FR: 'Friday', SA: 'Saturday', SU: 'Sunday' };
  if (r.freq === 'weekly') {
    const days = r.days.length ? r.days : [['SU', 'MO', 'TU', 'WE', 'TH', 'FR', 'SA'][start.getDay()]];
    on = days.join(',') === 'MO,TU,WE,TH,FR' ? ' on weekdays' : ` on ${days.map((d) => names[d]).join(', ')}`;
  } else if (r.freq === 'monthly') {
    const m = /^(-?\d)(\w\w)$/.exec(r.position || '');
    on = m ? ` on the ${{ 1: 'first', 2: 'second', 3: 'third', 4: 'fourth', '-1': 'last' }[m[1]]} ${names[m[2]]}` : ` on day ${start.getDate()}`;
  } else if (r.freq === 'yearly') {
    on = ` on ${start.toLocaleDateString(undefined, { month: 'long', day: 'numeric' })}`;
  }
  const ends = r.ends === 'count' ? `, ${r.count} times` : r.ends === 'until' && r.until ? `, until ${parseDay(r.until).toLocaleDateString(undefined, { month: 'short', day: 'numeric', year: 'numeric' })}` : '';
  return `${every}${on}${ends}`;
}

function whenLine(it) {
  const last = addDays(it.e, -1);
  if (it.allDay) return it.e - it.s > 86400000 ? `${longDay(it.s)} – ${longDay(last)}` : longDay(it.s);
  if (ymd(it.s) === ymd(it.e) || (minutesOf(it.e) === 0 && dayDiff(it.s, it.e) === 1)) return `${longDay(it.s)} · ${timeLabel(it.s)} – ${timeLabel(it.e)}`;
  return `${longDay(it.s)}, ${timeLabel(it.s)} – ${longDay(it.e)}, ${timeLabel(it.e)}`;
}

const reminderText = (m) => (m === 0 ? 'At the start' : m % 1440 === 0 ? `${m / 1440} day${m === 1440 ? '' : 's'} before` : m % 60 === 0 ? `${m / 60} hour${m === 60 ? '' : 's'} before` : `${m} minutes before`);
export { reminderText };

async function openCard(it, anchor) {
  if (it.kind === 'birthday' || it.kind === 'anniversary') {
    const line = it.years ? (it.kind === 'birthday' ? `Turns ${it.years}` : `${it.years} years`) : '';
    popover(anchor, h('div', { class: 'card-ev' }, prefs.pictures() ? scene(it.theme) : null,
      h('div', { class: 'card-tools' }, iconButton('x', 'Close', closePopover)),
      h('div', { class: 'card-row' }, h('span', { class: 'swatch' }), h('div', {}, h('h2', {}, it.title), h('p', {}, longDay(it.s)), line ? h('p', { class: 'sub' }, line) : null)),
      h('div', { class: 'card-row' }, icon('user'), h('a', { href: `#/c/${it.contactId}`, onclick: closePopover }, 'Open contact'))), { wide: true });
    pop.querySelector('.swatch').style.background = it.color;
    return;
  }
  if (it.kind === 'subscribed') return subscribedCard(it, anchor);
  let data;
  try { data = await get(`/events/${it.id}?tz=${encodeURIComponent(TZ)}${it.at ? `&at=${encodeURIComponent(it.at)}` : ''}`); } catch (e) { return showError(e); }
  const v = data.event;
  const editHash = `#/calendar/edit/${it.id}${it.at ? `/${encodeURIComponent(it.at)}` : ''}`;
  const card = h('div', { class: 'card-ev' }, prefs.pictures() ? scene(it.theme) : null,
    h('div', { class: 'card-tools' },
      iconButton('edit', 'Edit event', () => { closePopover(); go(editHash); }),
      iconButton('trash', 'Delete event', () => { closePopover(); removeEvent(it, data); }),
      iconButton('x', 'Close', closePopover)),
    h('div', { class: 'card-row' }, h('span', { class: 'swatch' }),
      h('div', {}, h('h2', { class: it.status === 'cancelled' ? 'cancelled' : '' }, v.title || '(No title)'), h('p', {}, whenLine(it)),
        data.repeats ? h('p', { class: 'sub' }, describeRepeat(v.repeat, parseLocal(v.start))) : null,
        v.status !== 'confirmed' ? h('p', { class: 'sub' }, v.status === 'tentative' ? 'Tentative' : 'Cancelled') : null)),
    v.location ? h('div', { class: 'card-row' }, icon('pin'), h('span', {}, v.location)) : null,
    v.url ? h('div', { class: 'card-row' }, icon('link'), h('a', { href: v.url, target: '_blank', rel: 'noreferrer noopener' }, v.url)) : null,
    v.description ? h('div', { class: 'card-row' }, icon('note'), h('p', { class: 'desc' }, v.description)) : null,
    v.guests && v.guests.length ? h('div', { class: 'card-row' }, icon('users'), h('div', { class: 'card-guests' },
      h('span', { class: 'sub' }, guestSummary(v.guests)),
      v.organizer ? h('div', { class: 'card-guest s-accepted' }, h('span', {}, v.organizer), h('span', { class: 'sub' }, ' · organiser')) : null,
      v.guests.map((g) => h('div', { class: `card-guest s-${g.status}` }, h('span', {}, g.name || g.email), h('span', { class: 'sub' }, ` · ${GUEST_STATUS[g.status] || 'invited'}`))))) : null,
    it.rsvp ? h('div', { class: 'card-row card-answer' }, h('span', {}, 'Going?'), ANSWERS.map(([value, label]) => h('button', {
      type: 'button', class: `rsvp-btn${it.rsvp === value ? ' on' : ''}`, onclick: () => { closePopover(); answer(it, value); },
    }, label))) : null,
    v.reminders.length ? h('div', { class: 'card-row' }, icon('bell'), h('span', {}, v.reminders.map(reminderText).join(', '))) : null,
    h('div', { class: 'card-row' }, icon('calendar'), h('span', {}, it.calendar ? it.calendar.name : ''), v.busy ? null : h('span', { class: 'sub' }, ' · Free')));
  popover(anchor, card, { wide: true });
  pop.querySelector('.swatch').style.background = it.color;
}

// A subscribed calendar's event: shown, not changed; it can be copied.
async function subscribedCard(it, anchor) {
  let data;
  try { data = await get(`/subscribed/${it.id}?tz=${encodeURIComponent(TZ)}${it.at ? `&at=${encodeURIComponent(it.at)}` : ''}`); } catch (e) { return showError(e); }
  const v = data.event;
  const card = h('div', { class: 'card-ev' }, prefs.pictures() ? scene(it.theme) : null,
    h('div', { class: 'card-tools' }, iconButton('copy', 'Copy to my calendar', () => copyToMine(it)), iconButton('x', 'Close', closePopover)),
    h('div', { class: 'card-row' }, h('span', { class: 'swatch' }),
      h('div', {}, h('h2', {}, v.title || '(No title)'), h('p', {}, whenLine(it)), data.repeats ? h('p', { class: 'sub' }, describeRepeat(v.repeat, parseLocal(v.start))) : null)),
    v.location ? h('div', { class: 'card-row' }, icon('pin'), h('span', {}, v.location)) : null,
    v.url ? h('div', { class: 'card-row' }, icon('link'), h('a', { href: v.url, target: '_blank', rel: 'noreferrer noopener' }, v.url)) : null,
    v.description ? h('div', { class: 'card-row' }, icon('note'), h('p', { class: 'desc' }, v.description)) : null,
    h('div', { class: 'card-row' }, icon('link'), h('span', {}, `From ${it.calendar.name}`, h('span', { class: 'sub' }, ' · subscribed, read only'))));
  popover(anchor, card, { wide: true });
  pop.querySelector('.swatch').style.background = it.color;
}

async function copyToMine(it) {
  closePopover();
  let target = cal.calendars[0];
  if (cal.calendars.length > 1) {
    const pick = h('select', { class: 'input' }, cal.calendars.map((c) => h('option', { value: c.id }, c.name)));
    const chosen = await new Promise((resolve) => {
      let answer = null;
      dialog({ title: 'Copy to my calendar', body: h('label', { class: 'field' }, h('span', {}, 'Calendar'), pick), onclose: () => resolve(answer), actions: [{ label: 'Cancel' }, { label: 'Copy', kind: 'primary', run: () => { answer = Number(pick.value); } }] });
    });
    if (!chosen) return;
    target = cal.calendars.find((c) => c.id === chosen);
  }
  try {
    const r = await post(`/subscribed/${it.id}/copy`, { calId: target.id });
    await refreshCalendar();
    toast(`Copied to ${target.name}.`, { action: { label: 'Open', run: () => go(`#/calendar/edit/${r.id}`) } });
  } catch (e) { showError(e); }
}

// ----------------------------------------------------------- right click

const ANSWERS = [['accepted', 'Yes'], ['declined', 'No'], ['tentative', 'Maybe']];
const GUEST_STATUS = { accepted: 'going', declined: 'not going', tentative: 'maybe', 'needs-action': 'invited' };

// Everyone on the event: the organiser counts as going.
function guestSummary(guests) {
  const n = (s) => guests.filter((g) => g.status === s).length;
  const parts = [`${guests.length + 1} people`];
  parts.push(`${n('accepted') + 1} yes`);
  if (n('declined')) parts.push(`${n('declined')} no`);
  if (n('tentative')) parts.push(`${n('tentative')} maybe`);
  if (n('needs-action')) parts.push(`${n('needs-action')} waiting`);
  return parts.join(' · ');
}

function eventMenu(ev, it) {
  ev.preventDefault();
  ev.stopPropagation();
  closePopover();
  const at = { getBoundingClientRect: () => ({ left: ev.clientX, right: ev.clientX, top: ev.clientY, bottom: ev.clientY }) };
  if (it.kind === 'subscribed') {
    menu(at, [{ node: h('div', { class: 'menu-title' }, it.title || '(No title)') }, { node: h('div', { class: 'menu-sub' }, `From ${it.calendar.name}, read only`) },
      { label: 'Copy to my calendar', icon: 'copy', run: () => copyToMine(it) }]);
    return;
  }
  if (it.kind !== 'event') {
    menu(at, [{ node: h('div', { class: 'menu-title' }, it.title) }, { label: 'Open contact', icon: 'user', run: () => go(`#/c/${it.contactId}`) }]);
    return;
  }
  const invited = !!it.rsvp;
  const rsvp = h('div', { class: `menu-rsvp${invited ? '' : ' off'}`, title: invited ? '' : 'Only for invitations you received' },
    h('span', {}, 'Going?'),
    ANSWERS.map(([value, label]) => h('button', {
      type: 'button', class: `rsvp-btn${it.rsvp === value ? ' on' : ''}`, disabled: !invited, 'aria-pressed': String(it.rsvp === value),
      onclick: () => { closeMenu(); answer(it, value); },
    }, label)));
  const swatches = [['', 'Calendar colour', colorOf(it.calendar)], ...EVENT_COLORS.map(([name, label]) => [name, label, hexOf(name)])];
  const colors = h('div', { class: 'menu-colors' }, swatches.map(([value, label, hex]) => {
    const b = h('button', { type: 'button', class: `color-dot${it.ownColor === value ? ' on' : ''}`, title: label, 'aria-label': label, onclick: () => { closeMenu(); recolor(it, value); } });
    b.style.background = hex;
    return b;
  }));
  menu(at, [
    { node: h('div', { class: 'menu-title' }, it.title || '(No title)') },
    { node: rsvp },
    '-',
    { node: h('div', { class: 'menu-sub' }, 'Colour') },
    { node: colors },
    '-',
    { label: 'Edit', icon: 'edit', run: () => go(`#/calendar/edit/${it.id}${it.at ? `/${encodeURIComponent(it.at)}` : ''}`) },
    { label: 'Delete', icon: 'trash', danger: true, run: async () => { try { removeEvent(it, await load(it)); } catch (e) { showError(e); } } },
  ]);
}

const load = (it) => get(`/events/${it.id}?tz=${encodeURIComponent(TZ)}${it.at ? `&at=${encodeURIComponent(it.at)}` : ''}`);

async function answer(it, value) {
  try {
    const r = await post(`/events/${it.id}/reply`, { answer: value });
    const said = ANSWERS.find(([v]) => v === value)[1].toLowerCase();
    const failed = r.mailed && r.mailed.failed.length ? ` The organiser was not told: ${r.mailed.failed[0].error}` : '';
    toast(r.mailed && r.mailed.sent ? `Answered ${said}; the organiser was told.` : `Answered ${said}.${failed}`, { error: !!failed });
    refreshCalendar();
  } catch (e) { showError(e); }
}

async function recolor(it, value) {
  try {
    const data = await load(it);
    let scope = 'all';
    if (data.repeats && it.at) {
      scope = await askScope('Recolour');
      if (!scope) return;
    }
    await put(`/events/${it.id}`, { etag: data.etag, tz: TZ, scope, at: it.at, event: { ...data.event, color: value } });
    refreshCalendar();
  } catch (e) { showError(e); }
}

// -------------------------------------------------------- repeating events

export function askScope(verb, { allowOne = true, allowFollowing = true } = {}) {
  return new Promise((resolve) => {
    let answer = null;
    const options = [allowOne && ['one', 'This event'], allowFollowing && ['following', 'This and following events'], ['all', 'All events']].filter(Boolean);
    const radios = options.map(([value, label], i) => h('label', { class: 'check' }, h('input', { type: 'radio', name: 'scope', value, checked: i === 0 }), h('span', {}, label)));
    dialog({
      title: `${verb} recurring event`,
      body: h('div', { class: 'scope' }, radios),
      onclose: () => resolve(answer),
      actions: [{ label: 'Cancel' }, { label: 'OK', kind: 'primary', run: () => { answer = radios.map((r) => r.querySelector('input')).find((i) => i.checked).value; } }],
    });
  });
}

async function removeEvent(it, data) {
  let scope = 'all';
  if (data.repeats && it.at) {
    scope = await askScope('Delete');
    if (!scope) return;
  }
  let notify = false;
  if (data.event.guests && data.event.guests.length) {
    const mail = await get('/mail').catch(() => ({ configured: false }));
    if (mail.configured && (!data.event.organizer || (mail.mine || []).includes(data.event.organizer))) {
      notify = await confirmDialog('Tell the guests?', 'Send a cancellation to everyone invited?', 'Send');
    }
  }
  try {
    const r = await post(`/events/${it.id}/delete`, { etag: data.etag, tz: TZ, scope, at: it.at, notify });
    await refreshCalendar();
    if (r.deleted && r.trashId) {
      toast('Event deleted.', { action: { label: 'Undo', run: async () => { await post(`/calendars/${it.calId}/trash/restore`, { ids: [r.trashId] }); refreshCalendar(); } } });
    } else toast('Event deleted.');
  } catch (e) { showError(e); }
}

// What a new event starts with, from Settings → Notifications.
export function defaultReminders(allDay) {
  const m = allDay ? prefs.allDayReminder() : prefs.reminder();
  return m < 0 ? [] : [m];
}

// ------------------------------------------------------- creating quickly

function quickCreate(ev, { allDay, start, end }) {
  if (ev && ev.target.closest('.chip-ev, .tg-ev, .more, .dnum')) return;
  const writable = cal.calendars.filter((c) => !cal.hidden.has(c.id));
  const calendars = writable.length ? writable : cal.calendars;
  if (!calendars.length) return;
  const s = allDay ? parseDay(ymd(start)) : start;
  const e = end || (allDay ? s : addMinutes(s, prefs.length()));
  const titleIn = h('input', { class: 'input big', placeholder: 'Add title', 'aria-label': 'Title' });
  const pick = h('select', { class: 'input', 'aria-label': 'Calendar' }, calendars.map((c) => h('option', { value: c.id }, c.name)));
  const form = () => ({
    title: titleIn.value.trim(), allDay, timezone: TZ, busy: !allDay, status: 'confirmed', reminders: defaultReminders(allDay),
    start: allDay ? ymd(s) : fmtLocal(s), end: allDay ? ymd(e) : fmtLocal(e),
  });
  const save = async () => {
    try {
      await post(`/calendars/${pick.value}/events`, { tz: TZ, event: form() });
      closePopover();
      await refreshCalendar();
    } catch (err) { showError(err); }
  };
  const more = () => {
    sessionStorage.setItem('davit.cal.draft', JSON.stringify({ ...form(), calId: Number(pick.value) }));
    closePopover();
    go('#/calendar/new');
  };
  const anchor = ev ? { left: ev.clientX, right: ev.clientX, top: ev.clientY, bottom: ev.clientY } : mainEl.getBoundingClientRect();
  popover(anchor, h('form', { class: 'quick', onsubmit: (x) => { x.preventDefault(); save(); } },
    h('div', { class: 'card-tools' }, iconButton('x', 'Close', closePopover)),
    titleIn,
    h('p', { class: 'sub' }, allDay ? (dayDiff(s, e) > 0 ? `${longDay(s)} – ${longDay(e)}` : longDay(s)) : `${longDay(s)} · ${timeLabel(s)} – ${timeLabel(e)}`),
    calendars.length > 1 ? pick : null,
    h('div', { class: 'quick-foot' }, button('More options', more, { kind: 'text' }), button('Save', null, { kind: 'primary', type: 'submit' }))));
}

// Dragging down an empty stretch of a day picks the new event's time.
function selectable(col, day) {
  col.addEventListener('pointerdown', (down) => {
    if (down.button !== 0 || down.target !== col) return;
    const rect = col.getBoundingClientRect();
    const at = (y) => Math.max(0, Math.min(24 * 60, Math.round((((y - rect.top) * 60) / HOUR) / 15) * 15));
    const first = Math.floor(at(down.clientY) / 30) * 30;
    let last = first + 60;
    const ghost = h('div', { class: 'tg-ghost' });
    const draw = () => { ghost.style.top = `${(Math.min(first, last) * HOUR) / 60}px`; ghost.style.height = `${(Math.abs(last - first) * HOUR) / 60}px`; };
    let moved = false;
    const move = (ev) => {
      if (!moved && Math.abs(ev.clientY - down.clientY) < 6) return;
      if (!moved) { moved = true; add(col, ghost); }
      last = Math.max(at(ev.clientY), first + 15);
      draw();
    };
    const up = (ev) => {
      removeEventListener('pointermove', move);
      removeEventListener('pointerup', up);
      ghost.remove();
      const s = addMinutes(day, first);
      quickCreate(ev, { allDay: false, start: s, end: addMinutes(day, moved ? last : first + prefs.length()) });
    };
    addEventListener('pointermove', move);
    addEventListener('pointerup', up);
  });
}

// ------------------------------------------------------------- dragging

// Moving an event by dragging it, and in the day and week grid making it
// longer or shorter by its bottom edge. The change is saved as if made in
// the editor; for a repeating event the usual question is asked.
function draggable(el, it, where) {
  if (it.kind !== 'event') return;
  el.addEventListener('pointerdown', (down) => {
    if (down.button !== 0) return;
    const resizing = down.target.classList.contains('grip');
    const col = el.closest('.tg-col');
    const startX = down.clientX, startY = down.clientY;
    const startHeight = el.offsetHeight;
    let moved = false, minutes = 0, days = 0;
    const move = (ev) => {
      const dx = ev.clientX - startX, dy = ev.clientY - startY;
      if (!moved && Math.hypot(dx, dy) < 6) return;
      if (!moved) { moved = true; el.classList.add('dragging'); el.setPointerCapture(down.pointerId); closePopover(); }
      if (where === 'grid') {
        minutes = Math.round(((dy * 60) / HOUR) / 15) * 15;
        const width = col ? col.offsetWidth : 1;
        days = resizing ? 0 : Math.round(dx / width);
        if (resizing) el.style.height = `${Math.max(18, startHeight + (minutes * HOUR) / 60)}px`;
        else el.style.transform = `translate(${days * width}px, ${(minutes * HOUR) / 60}px)`;
      } else {
        const cell = document.elementsFromPoint(ev.clientX, ev.clientY).find((x) => x.dataset && x.dataset.day);
        if (cell) days = dayDiff(it.s, parseDay(cell.dataset.day));
        el.style.transform = `translate(${dx}px, ${dy}px)`;
      }
    };
    const up = async () => {
      removeEventListener('pointermove', move);
      removeEventListener('pointerup', up);
      if (!moved) return;
      el.dragged = true;
      setTimeout(() => { el.dragged = false; }, 0);
      if (!minutes && !days) { el.style.transform = ''; el.classList.remove('dragging'); render(); return; }
      await shift(it, resizing ? 0 : days * 1440 + minutes, resizing ? minutes : days * 1440 + minutes);
    };
    addEventListener('pointermove', move);
    addEventListener('pointerup', up);
  });
}

async function shift(it, startBy, endBy) {
  try {
    const data = await get(`/events/${it.id}?tz=${encodeURIComponent(TZ)}${it.at ? `&at=${encodeURIComponent(it.at)}` : ''}`);
    const v = { ...data.event };
    let scope = 'all';
    if (data.repeats && it.at) {
      scope = await askScope('Change');
      if (!scope) return render();
    }
    if (v.allDay) {
      v.start = ymd(addDays(parseDay(v.start), Math.round(startBy / 1440)));
      v.end = ymd(addDays(parseDay(v.end), Math.round(endBy / 1440)));
    } else {
      const s = addMinutes(parseLocal(v.start), startBy);
      let e = addMinutes(parseLocal(v.end), endBy);
      if (e <= s) e = addMinutes(s, 15);
      v.start = fmtLocal(s);
      v.end = fmtLocal(e);
    }
    await put(`/events/${it.id}`, { etag: data.etag, tz: TZ, scope, at: it.at, event: v });
  } catch (e) { showError(e); }
  refreshCalendar();
}

// --------------------------------------------------------------- sidebar

let miniMonth = null;

export function renderCalendarSide(side) {
  sideEl = side;
  clear(side);
  add(side, h('button', { class: 'create', type: 'button', onclick: () => go('#/calendar/new') }, icon('plus'), 'Create'));
  miniMonth = new Date(cal.date.getFullYear(), cal.date.getMonth(), 1);
  add(side, mini());
  const head = h('div', { class: 'nav-head' }, 'My calendars', iconButton('plus', 'New calendar', () => calendarSettings(null)));
  add(side, head);
  // Opened on a page that does not load them, such as Settings. The sidebar
  // may show something else by the time they are here.
  if (!cal.calendars.length) ensureCalendars().then(() => { if (cal.calendars.length && side.contains(head)) renderCalendarSide(side); }, showError);
  for (const c of cal.calendars) {
    const box = h('input', { type: 'checkbox', checked: !cal.hidden.has(c.id), 'aria-label': `Show ${c.name}` });
    box.style.accentColor = colorOf(c);
    box.onchange = () => { if (box.checked) cal.hidden.delete(c.id); else cal.hidden.add(c.id); saveHidden(); refreshCalendar(); };
    const more = iconButton('more', `Options for ${c.name}`, (ev) => {
      ev.preventDefault();
      menu(ev.currentTarget, [
        { label: 'Display this only', icon: 'eye', run: () => { cal.hidden = new Set([...cal.calendars.map((x) => x.id), 'birthdays'].filter((x) => x !== c.id)); saveHidden(); refreshCalendar(); } },
        { label: 'Settings and colour', icon: 'settings', run: () => calendarSettings(c) },
        { label: 'Import events', icon: 'upload', run: () => importDialog(c) },
        { label: 'Export', icon: 'download', run: () => { location.href = `/api/calendars/${c.id}/export`; } },
        { label: `Trash${c.trash ? ` (${c.trash})` : ''}`, icon: 'trash', run: () => trashDialog(c) },
        cal.calendars.length > 1 ? '-' : null,
        cal.calendars.length > 1 ? { label: 'Delete calendar', icon: 'trash', danger: true, run: () => deleteCalendar(c) } : null,
      ]);
    }, 'nav-more');
    add(side, h('label', { class: 'cal-item' }, box, h('span', { class: 'nav-label' }, c.name), more));
  }
  add(side, h('div', { class: 'nav-head' }, 'Other calendars', iconButton('plus', 'Subscribe by address', () => subscribeDialog())));
  for (const s of cal.subs) {
    const key = `s${s.id}`;
    const box = h('input', { type: 'checkbox', checked: !cal.hidden.has(key), 'aria-label': `Show ${s.name}` });
    box.style.accentColor = colorOf(s);
    box.onchange = () => { if (box.checked) cal.hidden.delete(key); else cal.hidden.add(key); saveHidden(); refreshCalendar(); };
    const more = iconButton('more', `Options for ${s.name}`, (ev) => {
      ev.preventDefault();
      menu(ev.currentTarget, [
        { label: 'Refresh now', icon: 'sync', run: () => refreshSub(s) },
        { label: 'Settings and colour', icon: 'settings', run: () => subSettings(s) },
        '-',
        { label: 'Unsubscribe', icon: 'trash', danger: true, run: () => unsubscribe(s) },
      ]);
    }, 'nav-more');
    add(side, h('label', { class: 'cal-item', title: s.error ? `Last refresh failed: ${s.error}` : '' }, box, h('span', { class: 'nav-label' }, s.name), s.error ? h('span', { class: 'nav-count warn' }, '!') : null, more));
  }
  const bday = h('input', { type: 'checkbox', checked: !cal.hidden.has('birthdays'), 'aria-label': 'Show birthdays' });
  bday.style.accentColor = BIRTHDAY_COLOR;
  bday.onchange = () => { if (bday.checked) cal.hidden.delete('birthdays'); else cal.hidden.add('birthdays'); saveHidden(); refreshCalendar(); };
  add(side, h('label', { class: 'cal-item' }, bday, h('span', { class: 'nav-label' }, 'Birthdays'), h('span', { class: 'nav-count', title: 'From your contacts' }, icon('cake'))));
}

function mini() {
  const box = h('div', { class: 'mini' });
  const draw = () => {
    const first = startOfWeek(miniMonth);
    const [from, to] = range();
    const today = ymd(new Date());
    add(clear(box),
      h('div', { class: 'mini-head' }, h('strong', {}, monthTitle(miniMonth)),
        iconButton('left', 'Previous month', () => { miniMonth = new Date(miniMonth.getFullYear(), miniMonth.getMonth() - 1, 1); draw(); }),
        iconButton('right', 'Next month', () => { miniMonth = new Date(miniMonth.getFullYear(), miniMonth.getMonth() + 1, 1); draw(); })),
      h('div', { class: 'mini-grid' },
        Array.from({ length: 7 }, (_, i) => h('span', { class: 'mini-wd' }, dayName(addDays(first, i), 'narrow'))),
        Array.from({ length: 42 }, (_, i) => {
          const d = addDays(first, i);
          const inView = d >= from && d < to && cal.view !== 'month' && cal.view !== 'agenda';
          return h('button', {
            type: 'button', class: `mini-day${d.getMonth() !== miniMonth.getMonth() ? ' outside' : ''}${ymd(d) === today ? ' today' : ''}${ymd(d) === ymd(cal.date) ? ' chosen' : ''}${inView ? ' inview' : ''}`,
            onclick: () => { document.body.classList.remove('nav-open'); goTo(cal.view, d); },
          }, String(d.getDate()));
        })));
  };
  draw();
  return box;
}

// -------------------------------------------------------------- calendars

function calendarSettings(c) {
  const name = h('input', { class: 'input', value: c ? c.name : '', placeholder: 'Name' });
  let color = c ? colorOf(c).toUpperCase() : PALETTE[0][0];
  const swatches = h('div', { class: 'swatches', role: 'radiogroup', 'aria-label': 'Colour' });
  const drawSwatches = () => add(clear(swatches), PALETTE.map(([hex, label]) => {
    const b = h('button', { type: 'button', class: `swatch-pick${hex === color ? ' on' : ''}`, title: label, 'aria-label': label, role: 'radio', 'aria-checked': String(hex === color), onclick: () => { color = hex; drawSwatches(); } });
    b.style.background = hex;
    return b;
  }));
  drawSwatches();
  dialog({
    title: c ? 'Calendar settings' : 'New calendar',
    body: [h('label', { class: 'field' }, h('span', {}, 'Name'), name), h('div', { class: 'field' }, h('span', {}, 'Colour'), swatches),
      c ? h('p', { class: 'hint' }, 'Sync address: ', h('code', {}, c.syncPath)) : h('p', { class: 'hint' }, 'Phones see a new calendar after DAVx5 refreshes its calendar list.')],
    actions: [{ label: 'Cancel' }, {
      label: c ? 'Save' : 'Create', kind: 'primary',
      run: async () => {
        if (c) await put(`/calendars/${c.id}`, { name: name.value, color });
        else await post('/calendars', { name: name.value, color });
        await refreshCalendar();
        if (sideEl) renderCalendarSide(sideEl);
      },
    }],
  });
  name.focus();
}

async function deleteCalendar(c) {
  if (!await confirmDialog('Delete calendar', `Delete "${c.name}"? It must hold no events, and its trash must be empty.`, 'Delete', { danger: true })) return;
  try { await del(`/calendars/${c.id}`); cal.hidden.delete(c.id); saveHidden(); await refreshCalendar(); if (sideEl) renderCalendarSide(sideEl); } catch (e) { showError(e); }
}

// ------------------------------------------------------- subscriptions

const EVERY = [[1, 'Every hour'], [3, 'Every 3 hours'], [6, 'Every 6 hours'], [12, 'Every 12 hours'], [24, 'Once a day'], [168, 'Once a week']];

function colorPicker(initial) {
  let color = initial;
  const box = h('div', { class: 'swatches', role: 'radiogroup', 'aria-label': 'Colour' });
  const draw = () => add(clear(box), PALETTE.map(([hex, label]) => {
    const b = h('button', { type: 'button', class: `swatch-pick${hex === color ? ' on' : ''}`, title: label, 'aria-label': label, role: 'radio', 'aria-checked': String(hex === color), onclick: () => { color = hex; draw(); } });
    b.style.background = hex;
    return b;
  }));
  draw();
  return { el: box, value: () => color };
}

export function subscribeDialog(after) {
  const url = h('input', { class: 'input', type: 'url', placeholder: 'https://… or webcal://…', autocomplete: 'off', spellcheck: false });
  const name = h('input', { class: 'input', placeholder: 'Taken from the calendar if left empty' });
  const every = h('select', { class: 'input' }, EVERY.map(([v, l]) => h('option', { value: v, selected: v === 6 }, l)));
  const colors = colorPicker(PALETTE[7][0]);
  dialog({
    title: 'Subscribe to a calendar',
    body: [
      h('p', {}, 'Paste the address of a calendar published on the web (an .ics or webcal:// link). Davit shows its events and keeps them up to date; it cannot change them.'),
      h('label', { class: 'field' }, h('span', {}, 'Address'), url),
      h('p', { class: 'hint' }, 'From Google Calendar: the calendar\'s settings → Integrate calendar → Secret address in iCal format. From Outlook: Settings → Calendar → Shared calendars → Publish a calendar → ICS link. From iCloud: share the calendar as a public calendar. The address works like a password: anyone who has it can read the calendar, so Davit keeps it private.'),
      h('label', { class: 'field' }, h('span', {}, 'Name'), name),
      h('div', { class: 'field' }, h('span', {}, 'Colour'), colors.el),
      h('label', { class: 'field' }, h('span', {}, 'Check for changes'), every),
    ],
    actions: [{ label: 'Cancel' }, {
      label: 'Subscribe', kind: 'primary',
      run: async () => {
        const r = await post('/subscriptions', { url: url.value, name: name.value, color: colors.value(), everyHours: Number(every.value) });
        toast(`Subscribed to ${r.name}: ${r.events} event${r.events === 1 ? '' : 's'}.`);
        await refreshCalendar();
        if (sideEl) renderCalendarSide(sideEl);
        if (after) after();
      },
    }],
  });
  url.focus();
}

export function subSettings(s, after) {
  const name = h('input', { class: 'input', value: s.name });
  const url = h('input', { class: 'input', type: 'url', value: s.url, autocomplete: 'off', spellcheck: false });
  const every = h('select', { class: 'input' }, EVERY.map(([v, l]) => h('option', { value: v, selected: v === s.everyHours }, l)));
  const colors = colorPicker(colorOf(s).toUpperCase());
  dialog({
    title: 'Subscription settings',
    body: [h('label', { class: 'field' }, h('span', {}, 'Name'), name), h('div', { class: 'field' }, h('span', {}, 'Colour'), colors.el),
      h('label', { class: 'field' }, h('span', {}, 'Check for changes'), every), h('label', { class: 'field' }, h('span', {}, 'Address'), url),
      s.error ? h('p', { class: 'form-error' }, `Last refresh failed: ${s.error}`) : h('p', { class: 'hint' }, s.updated ? `Last changed ${new Date(s.updated * 1000).toLocaleString()}; checked ${new Date(s.fetched * 1000).toLocaleString()}.` : '')],
    actions: [{ label: 'Cancel' }, {
      label: 'Save', kind: 'primary',
      run: async () => {
        await put(`/subscriptions/${s.id}`, { name: name.value, url: url.value, color: colors.value(), everyHours: Number(every.value) });
        await refreshCalendar();
        if (sideEl) renderCalendarSide(sideEl);
        if (after) after();
      },
    }],
  });
}

export async function refreshSub(s, after) {
  try {
    await post(`/subscriptions/${s.id}/refresh`, {});
    toast(`${s.name} is up to date.`);
  } catch (e) { showError(e); }
  await refreshCalendar();
  if (sideEl) renderCalendarSide(sideEl);
  if (after) after();
}

export async function unsubscribe(s, after) {
  if (!await confirmDialog('Unsubscribe', `Stop showing "${s.name}"? Its events disappear from Davit; the calendar itself is not touched.`, 'Unsubscribe', { danger: true })) return;
  try {
    await del(`/subscriptions/${s.id}`);
    cal.hidden.delete(`s${s.id}`);
    saveHidden();
  } catch (e) { showError(e); }
  await refreshCalendar();
  if (sideEl) renderCalendarSide(sideEl);
  if (after) after();
}

export function importDialog(target) {
  const file = h('input', { type: 'file', accept: '.ics,text/calendar', class: 'input' });
  const pick = h('select', { class: 'input' }, cal.calendars.map((c) => h('option', { value: c.id, selected: target && c.id === target.id }, c.name)));
  const result = h('div', { class: 'import-result', hidden: true });
  dialog({
    title: 'Import events',
    body: [
      h('p', {}, 'Choose an iCalendar (.ics) file. From Google Calendar: Settings → Import & export → Export, then unzip the download; it holds one .ics file per calendar.'),
      h('label', { class: 'field' }, h('span', {}, 'File'), file),
      h('label', { class: 'field' }, h('span', {}, 'Add to calendar'), pick),
      h('p', { class: 'hint' }, 'An event that is already here (same ID) is updated, not duplicated, so importing twice is safe.'),
      result,
    ],
    actions: [{ label: 'Close' }, {
      label: 'Import', kind: 'primary',
      run: async () => {
        if (!file.files[0]) { toast('Choose a file first.'); return false; }
        const r = await api('POST', `/calendars/${pick.value}/import`, await file.files[0].text(), { raw: true });
        add(clear(result), h('p', {}, icon('check'), ` ${r.created} added, ${r.updated} updated, ${r.unchanged} already up to date${r.skipped ? `, ${r.skipped} tasks or notes left out` : ''}.`),
          r.failedCount ? h('div', { class: 'form-error' }, h('p', {}, `${r.failedCount} could not be read:`), h('ul', {}, r.failed.map((f) => h('li', {}, f)))) : null);
        result.hidden = false;
        file.value = '';
        await refreshCalendar();
        return false;
      },
    }],
  });
}

async function trashDialog(c) {
  let items;
  try { items = (await get(`/calendars/${c.id}/trash`)).items; } catch (e) { return showError(e); }
  const list = h('div', { class: 'trash-list' });
  const draw = () => add(clear(list), items.length ? items.map((t) => h('div', { class: 'trash-item' },
    h('div', {}, h('strong', {}, t.summary || '(No title)'), h('span', { class: 'sub' }, ` deleted ${new Date(t.deleted * 1000).toLocaleString()}${t.source ? ` by ${t.source}` : ''}`)),
    button('Restore', async () => {
      try { await post(`/calendars/${c.id}/trash/restore`, { ids: [t.id] }); items = items.filter((x) => x !== t); draw(); refreshCalendar(); } catch (e) { showError(e); }
    }, { kind: 'text' }))) : h('p', { class: 'hint' }, 'The trash is empty.'));
  draw();
  dialog({
    title: `Trash · ${c.name}`, wide: true, body: [h('p', { class: 'hint' }, 'Deleted events wait here, whether deleted here or on a phone. A restored event returns to phones on their next sync.'), list],
    actions: [{ label: 'Close' }, {
      label: 'Empty trash', kind: 'danger',
      run: async () => {
        if (!items.length || !await confirmDialog('Empty trash', `Delete ${items.length} event${items.length === 1 ? '' : 's'} for good? This cannot be undone.`, 'Empty trash', { danger: true })) return false;
        await post(`/calendars/${c.id}/trash/purge`, { all: true });
        refreshCalendar();
        return true;
      },
    }],
  });
}

// --------------------------------------------------------------- keyboard

export function calendarKey(ev) {
  const keys = { t: () => goTo(cal.view, new Date()), j: () => step(1), n: () => step(1), k: () => step(-1), p: () => step(-1),
    d: () => goTo('day', cal.date), w: () => goTo('week', cal.date), m: () => goTo('month', cal.date), a: () => goTo('agenda', cal.date), c: () => go('#/calendar/new') };
  const run = keys[ev.key];
  if (!run) return false;
  ev.preventDefault();
  run();
  return true;
}
