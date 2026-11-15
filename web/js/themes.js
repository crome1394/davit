// Little illustrations for events, drawn for Davit: a birthday gets
// balloons and confetti, a flight a plane crossing the sky, and so on.
// What an event is about is guessed from its title; birthdays and
// anniversaries from contacts are known for certain.
//
// All motion is CSS (app.css, "themes"), so it stops for anyone who asks
// their system for reduced motion.

import { h } from './dom.js';

const RULES = [
  ['birthday', /\b(birthday|bday|b-day|turns \d+)\b/i],
  ['love', /\b(anniversary|wedding|valentine|date night)\b/i],
  ['flight', /\b(flight|fly(ing)? to|boarding|airport|layover)\b/i],
  ['travel', /\b(vacation|holiday|trip|hotel|check-?in|getaway|cruise|beach)\b/i],
  ['meal', /\b(breakfast|brunch|lunch|dinner|restaurant|coffee|bbq|barbecue|picnic)\b/i],
  ['fitness', /\b(gym|workout|run|running|yoga|swim|swimming|training|hike|hiking|cycling|tennis|soccer|football|golf|pilates)\b/i],
  ['health', /\b(doctor|dentist|dr\.|clinic|hospital|physio|check-?up|vaccine|surgery)\b/i],
  ['party', /\b(party|celebration|concert|festival|graduation|game night)\b/i],
];
// "AC 123", "UA1234": an airline code and a flight number, in capitals.
const FLIGHT_NUMBER = /\b[A-Z][A-Z0-9]\s?\d{2,4}\b/;

export function themeOf(item) {
  if (item.kind === 'birthday') return 'birthday';
  if (item.kind === 'anniversary') return 'love';
  const text = `${item.title || ''} ${item.location || ''}`;
  for (const [name, re] of RULES) if (re.test(text)) return name;
  if (FLIGHT_NUMBER.test(item.title || '')) return 'flight';
  return '';
}

// The small icon shown before a title in the grids.
// Only where it says something a title may not: the scenes on the cards
// cover the rest.
export const THEME_ICON = { birthday: 'cake', love: 'heart', flight: 'plane' };

const NS = 'http://www.w3.org/2000/svg';
function s(tag, attrs = {}, ...kids) {
  const el = document.createElementNS(NS, tag);
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, String(v));
  for (const kid of kids) if (kid) el.append(kid);
  return el;
}
const svg = (cls, ...kids) => s('svg', { viewBox: '0 0 320 96', preserveAspectRatio: 'xMidYMid slice', class: `scene ${cls}`, 'aria-hidden': 'true' }, ...kids);

// Confetti pieces at fixed spots; each falls with its own delay (CSS).
function confetti(n, colors) {
  return Array.from({ length: n }, (_, i) => s('rect', {
    class: `bit b${i % 6}`, x: (i * 37 + 11) % 320, y: -8, width: 5, height: 9, rx: 1, fill: colors[i % colors.length],
  }));
}

function balloon(x, color, i) {
  return s('g', { class: `balloon r${i}` },
    s('path', { d: `M${x} 70 q -4 10 2 24`, stroke: 'currentColor', 'stroke-width': 1, fill: 'none', opacity: '.5' }),
    s('ellipse', { cx: x, cy: 58, rx: 11, ry: 14, fill: color }),
    s('ellipse', { cx: x - 4, cy: 52, rx: 3, ry: 4, fill: '#fff', opacity: '.45' }));
}

function heart(x, y, size, color, i) {
  const k = size / 10;
  return s('path', { class: `float f${i}`, fill: color, transform: `translate(${x} ${y}) scale(${k})`, d: 'M0 3 C0 -1 5 -2 6 2 C7 -2 12 -1 12 3 C12 7 6 10 6 12 C6 10 0 7 0 3Z' });
}

const SCENES = {
  birthday: () => svg('birthday',
    ...confetti(18, ['#f59e0b', '#ef4444', '#3b82f6', '#10b981', '#a855f7', '#ec4899']),
    balloon(40, '#ef4444', 0), balloon(70, '#3b82f6', 1), balloon(250, '#f59e0b', 2), balloon(282, '#10b981', 3),
    s('g', { class: 'cake' },
      s('rect', { x: 128, y: 58, width: 64, height: 26, rx: 4, fill: '#f9a8d4' }),
      s('rect', { x: 128, y: 66, width: 64, height: 5, fill: '#fff', opacity: '.7' }),
      s('rect', { x: 140, y: 46, width: 4, height: 12, fill: '#60a5fa' }),
      s('rect', { x: 158, y: 46, width: 4, height: 12, fill: '#fbbf24' }),
      s('rect', { x: 176, y: 46, width: 4, height: 12, fill: '#34d399' }),
      s('ellipse', { class: 'flame', cx: 142, cy: 42, rx: 3, ry: 5, fill: '#f97316' }),
      s('ellipse', { class: 'flame', cx: 160, cy: 42, rx: 3, ry: 5, fill: '#f97316' }),
      s('ellipse', { class: 'flame', cx: 178, cy: 42, rx: 3, ry: 5, fill: '#f97316' }))),
  love: () => svg('love', ...[[40, 70, 16], [90, 80, 10], [150, 72, 22], [210, 84, 12], [262, 74, 18], [300, 86, 9]].map(([x, y, z], i) => heart(x, y, z, i % 2 ? '#fb7185' : '#e11d48', i))),
  flight: () => svg('flight',
    s('g', { class: 'clouds' },
      s('ellipse', { cx: 60, cy: 70, rx: 30, ry: 9, fill: '#fff', opacity: '.8' }),
      s('ellipse', { cx: 220, cy: 30, rx: 26, ry: 8, fill: '#fff', opacity: '.7' }),
      s('ellipse', { cx: 300, cy: 76, rx: 22, ry: 7, fill: '#fff', opacity: '.8' })),
    s('path', { class: 'trail', d: 'M-10 80 Q 160 0 330 40', fill: 'none', stroke: '#fff', 'stroke-width': 2, 'stroke-dasharray': '4 6', opacity: '.8' }),
    s('g', { class: 'plane' },
      s('path', { d: 'M0 0 L26 -2 Q32 0 26 2 L0 0Z M8 -1 L2 -12 L6 -12 L16 -1Z M8 1 L2 12 L6 12 L16 1Z M1 -1 L-3 -6 L-1 -6 L4 -1Z', fill: '#fff' }))),
  travel: () => svg('travel',
    s('g', { class: 'sun' }, s('circle', { cx: 260, cy: 30, r: 14, fill: '#fbbf24' }),
      ...Array.from({ length: 8 }, (_, i) => s('rect', { x: 258, y: 6, width: 4, height: 8, rx: 2, fill: '#fbbf24', transform: `rotate(${i * 45} 260 30)` }))),
    s('path', { class: 'wave w1', d: 'M-40 70 q20 -8 40 0 t40 0 t40 0 t40 0 t40 0 t40 0 t40 0 t40 0 t40 0 V96 H-40Z', fill: '#38bdf8', opacity: '.7' }),
    s('path', { class: 'wave w2', d: 'M-40 80 q20 -8 40 0 t40 0 t40 0 t40 0 t40 0 t40 0 t40 0 t40 0 t40 0 V96 H-40Z', fill: '#0ea5e9' })),
  meal: () => svg('meal',
    s('ellipse', { cx: 160, cy: 72, rx: 46, ry: 10, fill: '#fff', opacity: '.9' }),
    s('path', { d: 'M126 68 q34 -34 68 0Z', fill: '#fff', opacity: '.95' }),
    ...[148, 160, 172].map((x, i) => s('path', { class: `steam s${i}`, d: `M${x} 30 q-6 -6 0 -12 q6 -6 0 -12`, fill: 'none', stroke: '#fff', 'stroke-width': 2.5, 'stroke-linecap': 'round', opacity: '.8' }))),
  fitness: () => svg('fitness',
    s('g', { class: 'lift' },
      s('rect', { x: 120, y: 46, width: 80, height: 6, rx: 3, fill: '#fff' }),
      s('rect', { x: 110, y: 34, width: 12, height: 30, rx: 3, fill: '#fff' }),
      s('rect', { x: 198, y: 34, width: 12, height: 30, rx: 3, fill: '#fff' }),
      s('rect', { x: 100, y: 38, width: 10, height: 22, rx: 3, fill: '#fff', opacity: '.8' }),
      s('rect', { x: 210, y: 38, width: 10, height: 22, rx: 3, fill: '#fff', opacity: '.8' }))),
  health: () => svg('health',
    s('path', { class: 'pulse', d: 'M0 56 H110 L122 30 L136 80 L148 44 L156 56 H320', fill: 'none', stroke: '#fff', 'stroke-width': 3, 'stroke-linejoin': 'round', 'stroke-linecap': 'round' })),
  party: () => svg('party', ...confetti(26, ['#fde047', '#f472b6', '#60a5fa', '#4ade80', '#fb923c', '#c084fc'])),
};

// A banner for the top of an event's card, or null for an ordinary event.
export function scene(theme) {
  const make = SCENES[theme];
  return make ? h('div', { class: `banner theme-${theme}` }, make()) : null;
}

// A burst of confetti over the page, at most once a day, for a birthday
// on the day itself.
export function celebrate(key) {
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  const today = new Date().toISOString().slice(0, 10);
  const mark = `davit.celebrated.${key}`;
  try {
    if (localStorage.getItem(mark) === today) return;
    localStorage.setItem(mark, today);
  } catch { /* storage unavailable: celebrate anyway */ }
  const colors = ['#f59e0b', '#ef4444', '#3b82f6', '#10b981', '#a855f7', '#ec4899'];
  const layer = h('div', { class: 'confetti', 'aria-hidden': 'true' });
  for (let i = 0; i < 70; i++) {
    const bit = h('span', {});
    bit.style.setProperty('--x', `${Math.random() * 100}vw`);
    bit.style.setProperty('--drift', `${(Math.random() - 0.5) * 30}vw`);
    bit.style.setProperty('--spin', `${Math.random() * 720 - 360}deg`);
    bit.style.setProperty('--delay', `${Math.random() * 0.6}s`);
    bit.style.setProperty('--fall', `${2.2 + Math.random() * 1.6}s`);
    bit.style.background = colors[i % colors.length];
    layer.append(bit);
  }
  document.body.append(layer);
  setTimeout(() => layer.remove(), 4500);
}
