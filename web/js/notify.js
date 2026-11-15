// Reminders in the browser: while Davit is open in a tab, an event's
// notifications (and, if wanted, birthdays) appear as system notifications,
// with a soft chime if wanted. Phones show the same reminders through their
// own calendar app; this is for the computer.
//
// Whether notifications are on and the chime are per browser (the
// browser's permission is too); the rest follows the account.

import { get } from './api.js';
import { toast } from './dom.js';
import { setting, go } from './app.js';

const pad = (n) => String(n).padStart(2, '0');
const ymd = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
const parseLocal = (s) => (s.length > 10 ? new Date(+s.slice(0, 4), +s.slice(5, 7) - 1, +s.slice(8, 10), +s.slice(11, 13), +s.slice(14, 16)) : new Date(+s.slice(0, 4), +s.slice(5, 7) - 1, +s.slice(8, 10)));
const TZ = Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC';

const local = (key, fallback) => { try { return localStorage.getItem(key) ?? fallback; } catch { return fallback; } };
const store = (key, value) => { try { localStorage.setItem(key, value); } catch { /* per device only */ } };

export const notifyPrefs = {
  enabled: () => local('davit.notify', 'on') === 'on',
  setEnabled: (on) => store('davit.notify', on ? 'on' : 'off'),
  sound: () => local('davit.notify.sound', 'on') === 'on',
  setSound: (on) => store('davit.notify.sound', on ? 'on' : 'off'),
  birthdays: () => setting('birthdayReminders', true) !== false,
  birthdayTime: () => setting('birthdayTime', '09:00'),
};

// Notifications need HTTPS (or this machine), and the browser's permission.
export function notifyState() {
  if (!('Notification' in window) || !window.isSecureContext) return 'unavailable';
  return Notification.permission; // 'default', 'granted' or 'denied'
}

export async function askPermission() {
  if (notifyState() === 'unavailable') return 'unavailable';
  try { return await Notification.requestPermission(); } catch { return Notification.permission; }
}

// A soft two-note chime, made on the spot: no sound file to load.
export function chime() {
  try {
    const ctx = new (window.AudioContext || window.webkitAudioContext)();
    [[784, 0], [1047, 0.18]].forEach(([freq, at]) => {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = 'sine';
      osc.frequency.value = freq;
      gain.gain.setValueAtTime(0.0001, ctx.currentTime + at);
      gain.gain.exponentialRampToValueAtTime(0.18, ctx.currentTime + at + 0.02);
      gain.gain.exponentialRampToValueAtTime(0.0001, ctx.currentTime + at + 0.6);
      osc.connect(gain).connect(ctx.destination);
      osc.start(ctx.currentTime + at);
      osc.stop(ctx.currentTime + at + 0.65);
    });
    setTimeout(() => ctx.close(), 1200);
  } catch { /* no sound then */ }
}

// Each reminder fires once, even with Davit open in several tabs.
function firstTime(key) {
  const mark = `davit.fired.${key}`;
  if (local(mark, '')) return false;
  store(mark, String(Date.now()));
  return true;
}

function forget() {
  try {
    const old = Date.now() - 3 * 86400000;
    for (let i = localStorage.length - 1; i >= 0; i--) {
      const k = localStorage.key(i);
      if (k && k.startsWith('davit.fired.') && Number(localStorage.getItem(k)) < old) localStorage.removeItem(k);
    }
  } catch { /* nothing to tidy */ }
}

export function show(title, body, onclick, key) {
  if (key && !firstTime(key)) return;
  if (notifyPrefs.sound()) chime();
  if (notifyState() === 'granted') {
    const n = new Notification(title, { body, icon: '/favicon.svg', tag: key || undefined });
    n.onclick = () => { window.focus(); if (onclick) onclick(); n.close(); };
    return;
  }
  // No permission: a message in the page, if anyone is looking.
  if (!document.hidden) toast(`${title}${body ? ` · ${body}` : ''}`, { ms: 20000, action: onclick ? { label: 'Open', run: onclick } : null });
}

const timeText = (d) => d.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' });

let items = [];
let loaded = 0;
let last = Date.now();

async function load() {
  const today = new Date();
  const from = ymd(new Date(today.getFullYear(), today.getMonth(), today.getDate()));
  const end = new Date(today.getFullYear(), today.getMonth(), today.getDate() + 9);
  try {
    const data = await get(`/events?from=${from}&to=${ymd(end)}&tz=${encodeURIComponent(TZ)}`);
    items = data;
    loaded = Date.now();
  } catch { /* try again next time */ }
}

// Which reminders came due since the last look.
function due(now) {
  const out = [];
  for (const e of items.events || []) {
    if (!e.reminders || !e.reminders.length || e.status === 'cancelled' || e.rsvp === 'declined') continue;
    const start = parseLocal(e.start);
    for (const m of e.reminders) {
      const at = start.getTime() - m * 60000;
      if (at > last && at <= now) out.push({ e, m, start });
    }
  }
  if (notifyPrefs.birthdays()) {
    const [hh, mm] = notifyPrefs.birthdayTime().split(':').map(Number);
    for (const d of items.dates || []) {
      const at = parseLocal(d.date);
      at.setHours(hh || 0, mm || 0, 0, 0);
      if (at.getTime() > last && at.getTime() <= now) out.push({ d });
    }
  }
  return out;
}

function tick() {
  const now = Date.now();
  if (!notifyPrefs.enabled()) { last = now; return; }
  // A computer that slept long does not get a burst of old reminders.
  if (now - last > 30 * 60000) last = now - 60000;
  for (const r of due(now)) {
    if (r.d) {
      const what = r.d.kind === 'birthday' ? 'birthday' : 'anniversary';
      const years = r.d.years ? (r.d.kind === 'birthday' ? ` (turns ${r.d.years})` : ` (${r.d.years} years)`) : '';
      show(`Today: ${r.d.name}'s ${what}`, years.trim(), () => go(`#/c/${r.d.contactId}`), `${r.d.kind}|${r.d.contactId}|${r.d.date}`);
      continue;
    }
    const { e, m, start } = r;
    const when = e.allDay ? start.toLocaleDateString(undefined, { weekday: 'long', month: 'long', day: 'numeric' })
      : m === 0 ? `Now, ${timeText(start)}` : `${start.toDateString() === new Date().toDateString() ? 'Today' : start.toLocaleDateString(undefined, { weekday: 'long' })} at ${timeText(start)}`;
    const body = [when, e.location].filter(Boolean).join(' · ');
    const open = e.subId ? () => go(`#/calendar/day/${e.start.slice(0, 10)}`) : () => go(`#/calendar/edit/${e.id}${e.at ? `/${encodeURIComponent(e.at)}` : ''}`);
    show(e.title || '(No title)', body, open, `${e.subId ? 's' : ''}${e.id}|${e.at || e.start}|${m}`);
  }
  last = now;
  if (now - loaded > 10 * 60000) load();
}

let timer = null;

export function startNotifier() {
  if (timer) return;
  forget();
  load();
  timer = setInterval(tick, 20000);
  // Changes made elsewhere count from the next look.
  window.addEventListener('focus', () => { if (Date.now() - loaded > 60000) load(); });
}

// After an event is saved here, its reminders count straight away.
export const refreshReminders = () => load();
