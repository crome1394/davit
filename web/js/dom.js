// Small DOM helpers shared by every view. Elements are always built with
// h(): contact data only ever becomes text nodes or attributes, never HTML.

export function h(tag, props, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props || {})) {
    if (v === null || v === undefined || v === false) continue;
    if (k === 'class') el.className = v;
    else if (k === 'for') el.htmlFor = v;
    else if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
    else if (k.startsWith('aria-') || k.startsWith('data-') || k === 'role' || k === 'list' || k === 'form') el.setAttribute(k, v === true ? '' : v);
    else if (k in el) el[k] = v;
    else el.setAttribute(k, v === true ? '' : v);
  }
  add(el, kids);
  return el;
}

// Appends children; arrays are flattened and null/false are skipped, which
// plain Node.append() would turn into the text "null".
export function add(el, ...kids) {
  for (const kid of kids.flat(Infinity)) {
    if (kid === null || kid === undefined || kid === false) continue;
    el.append(kid instanceof Node ? kid : document.createTextNode(String(kid)));
  }
  return el;
}

export function clear(el) {
  el.replaceChildren();
  return el;
}

// Icons are single stroked paths on a 24x24 grid, drawn for Davit.
const ICONS = {
  menu: 'M4 7h16M4 12h16M4 17h16',
  search: 'M11 4a7 7 0 1 0 0 14a7 7 0 0 0 0-14zM16.500 16.500L21 21',
  plus: 'M12 5v14M5 12h14',
  x: 'M6 6l12 12M18 6L6 18',
  check: 'M5 12.500l4.500 4.500L19 7',
  back: 'M20 12H5M11 6l-6 6l6 6',
  star: 'M12 3.500l2.600 5.400l5.900.800l-4.300 4.100l1 5.900L12 16.900l-5.200 2.800l1-5.900l-4.300-4.100l5.900-.800z',
  edit: 'M4 20h4L19 9l-4-4L4 16zM13.500 6.500l4 4',
  trash: 'M5 7h14M10 7V4h4v3M7 7l1 13h8l1-13M10 11v6M14 11v6',
  more: 'M12 5.500v.010M12 12v.010M12 18.500v.010',
  mail: 'M4 6h16v12H4zM4 7l8 6l8-6',
  phone: 'M6 4h3l2 5l-2 1.500a11 11 0 0 0 4.500 4.500L15 13l5 2v3a2 2 0 0 1-2 2A15 15 0 0 1 4 6a2 2 0 0 1 2-2z',
  pin: 'M12 21s7-6.200 7-11a7 7 0 0 0-14 0c0 4.800 7 11 7 11zM12 7.500a2.500 2.500 0 1 0 0 5a2.500 2.500 0 0 0 0-5z',
  calendar: 'M5 6h14v14H5zM5 10h14M9 3.500v4M15 3.500v4',
  link: 'M10 14a4 4 0 0 0 5.700 0l3-3a4 4 0 0 0-5.700-5.700l-1 1M14 10a4 4 0 0 0-5.700 0l-3 3a4 4 0 0 0 5.700 5.700l1-1',
  note: 'M6 4h9l4 4v12H6zM14 4v5h5M9 13h6M9 16.500h6',
  building: 'M5 20V5h9v15M14 10h5v10M3 20h18M8 8.500h3M8 12h3M8 15.500h3',
  label: 'M5 6h11l5 6l-5 6h-11a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2z',
  filter: 'M4 5h16l-6 7.500v5.500l-4 2v-7.500z',
  keep: 'M9 4h6M10 4v5l-3 4h10l-3-4V4M12 13v7',
  map: 'M9 4l-6 2v14l6-2l6 2l6-2V4l-6 2zM9 4v14M15 6v14',
  user: 'M12 4a4 4 0 1 0 0 8a4 4 0 0 0 0-8zM4.500 20c.800-4 3.800-6 7.500-6s6.700 2 7.500 6',
  users: 'M9 5a3.500 3.500 0 1 0 0 7a3.500 3.500 0 0 0 0-7zM2.500 20c.600-3.500 3.200-5.500 6.500-5.500s5.900 2 6.500 5.500M15.500 5.200a3.500 3.500 0 0 1 0 6.600M18 14.800c2 .700 3.200 2.500 3.600 5.200',
  merge: 'M6 4v5a6 6 0 0 0 6 6h0a6 6 0 0 0 6-6V4M12 15v5M9 17.500l3 3l3-3',
  upload: 'M12 16V4M7 9l5-5l5 5M5 20h14',
  download: 'M12 4v12M7 11l5 5l5-5M5 20h14',
  settings: 'M4 7h9M17 7h3M4 17h3M11 17h9M15 4.500v5M9 14.500v5',
  logout: 'M14 4h5v16h-5M4 12h11M11 8l4 4l-4 4',
  shield: 'M12 3l8 3v6c0 4.500-3.200 8-8 9c-4.800-1-8-4.500-8-9V6z',
  key: 'M8 11a4 4 0 1 0 0 8a4 4 0 0 0 0-8zM11 12.500L20 4M16 8l3 3M14 10l2 2',
  clock: 'M12 4a8 8 0 1 0 0 16a8 8 0 0 0 0-16zM12 8v4.500l3 2',
  qr: 'M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h2.500v2.500M20 14v2.500M14 20h2.500M20 19v1h-1',
  chat: 'M4 5h16v11H9l-5 4z',
  copy: 'M9 9h11v11H9zM5 15H4V4h11v1',
  book: 'M5 4h13v16H5zM5 16.500h13M9 8h5',
  down: 'M6 9l6 6l6-6',
  heart: 'M12 20s-7.500-4.600-7.500-10A4.300 4.300 0 0 1 12 7.500A4.300 4.300 0 0 1 19.500 10c0 5.400-7.500 10-7.500 10z',
  sync: 'M5 12a7 7 0 0 1 12-4.900L19 9M19 4v5h-5M19 12a7 7 0 0 1-12 4.900L5 15M5 20v-5h5',
  tool: 'M14 6a4 4 0 0 0 5 5l-9 9l-3-3l9-9M4.500 19.500l.010 0',
  archive: 'M4 5h16v4H4zM6 9v11h12V9M10 13h4',
  move: 'M4 7h6l2 2h8v10H4zM11 14h5M14 11.500l2.500 2.500L14 16.500',
  left: 'M15 6l-6 6l6 6',
  mail: 'M4 6h16v12H4zM4 7l8 6l8-6',
  right: 'M9 6l6 6l-6 6',
  cake: 'M4 20h16M5 20v-7h14v7M5 16c2 1.500 3.500 1.500 5 0c1.500 1.500 3 1.500 4.500 0c1.500 1.500 3 1.500 4.500 0M12 13V9M12 4.500c-1 1.200-1 2.200 0 3c1-.800 1-1.800 0-3z',
  plane: 'M3 13.500l7-2V5.500a2 2 0 0 1 4 0v6l7 2v2l-7-1.500V19l2 1.500V22l-4-1l-4 1v-1.500L10 19v-5l-7 1.500z',
  sun: 'M12 8a4 4 0 1 0 0 8a4 4 0 0 0 0-8zM12 2v2M12 20v2M4.900 4.900l1.400 1.400M17.700 17.700l1.400 1.400M2 12h2M20 12h2M4.900 19.100l1.400-1.400M17.700 6.300l1.400-1.400',
  cup: 'M5 9h11v5a5 5 0 0 1-5 5h-1a5 5 0 0 1-5-5zM16 10h1.500a2.500 2.500 0 0 1 0 5H16M8 3.500c-.800 1 .800 2 0 3M12 3.500c-.800 1 .800 2 0 3',
  bolt: 'M13 3L5 13.500h6L10 21l8-10.500h-6z',
  bell: 'M6 16V11a6 6 0 0 1 12 0v5l1.500 2h-15zM10 20.500a2 2 0 0 0 4 0',
  eye: 'M2.500 12s3.500-6.500 9.500-6.500s9.500 6.500 9.500 6.500s-3.500 6.500-9.500 6.500s-9.500-6.500-9.500-6.500zM12 9a3 3 0 1 0 0 6a3 3 0 0 0 0-6z',

};

export function icon(name, cls = '') {
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('class', `icon ${cls}`.trim());
  svg.setAttribute('aria-hidden', 'true');
  const path = document.createElementNS(ns, 'path');
  path.setAttribute('d', ICONS[name] || ICONS.x);
  svg.append(path);
  return svg;
}

export function iconButton(name, title, onclick, cls = '') {
  return h('button', { class: `icon-btn ${cls}`.trim(), type: 'button', title, 'aria-label': title, onclick }, icon(name));
}

export function button(label, onclick, { kind = '', icon: ic = null, type = 'button' } = {}) {
  return h('button', { class: `btn ${kind}`.trim(), type, onclick }, ic && icon(ic), label);
}

// ---- toasts

export function toast(message, { action = null, error = false, ms = 6000 } = {}) {
  const host = document.getElementById('toasts');
  const el = h('div', { class: 'toast' + (error ? ' error' : ''), role: error ? 'alert' : 'status' }, h('span', {}, message));
  const close = () => el.remove();
  if (action) {
    add(el, h('button', { type: 'button', class: 'toast-action', onclick: () => { close(); action.run(); } }, action.label));
  }
  add(el, iconButton('x', 'Dismiss', close));
  add(host, el);
  setTimeout(close, error ? ms * 1.500 : ms);
}

export function showError(e) {
  toast(e && e.message ? e.message : String(e), { error: true });
}

// ---- dialogs (the browser's own <dialog>: focus trap and Esc for free)

export function dialog({ title, body, actions = [], wide = false, onclose = null }) {
  const dlg = h('dialog', { class: 'dialog' + (wide ? ' wide' : '') });
  const close = () => { dlg.close(); };
  const foot = h('div', { class: 'dialog-foot' });
  for (const a of actions) {
    add(foot, button(a.label, async (ev) => {
      if (!a.run) return close();
      // Kept now: the event forgets its target once the handler awaits.
      const btn = ev.currentTarget;
      btn.disabled = true;
      try {
        if ((await a.run(close)) !== false) close();
      } catch (e) {
        showError(e);
      } finally {
        btn.disabled = false;
      }
    }, { kind: a.kind || '' }));
  }
  add(dlg, 
    h('div', { class: 'dialog-head' }, h('h2', {}, title), iconButton('x', 'Close', close)),
    h('div', { class: 'dialog-body' }, body),
    actions.length ? foot : null,
  );
  dlg.addEventListener('close', () => { dlg.remove(); if (onclose) onclose(); });
  dlg.addEventListener('click', (ev) => { if (ev.target === dlg) close(); });
  add(document.body, dlg);
  dlg.showModal();
  return { close, el: dlg };
}

export function confirmDialog(title, text, okLabel = 'OK', { danger = false } = {}) {
  return new Promise((resolve) => {
    let answer = false;
    dialog({
      title,
      body: h('p', {}, text),
      onclose: () => resolve(answer),
      actions: [
        { label: 'Cancel' },
        { label: okLabel, kind: danger ? 'danger' : 'primary', run: () => { answer = true; } },
      ],
    });
  });
}

export function promptDialog(title, label, value = '', okLabel = 'Save', { type = 'text', hint = '' } = {}) {
  return new Promise((resolve) => {
    let answer = null;
    const input = h('input', { type, value, class: 'input', autocomplete: 'off' });
    const form = h('form', { onsubmit: (ev) => { ev.preventDefault(); answer = input.value; d.close(); } },
      h('label', { class: 'field' }, h('span', {}, label), input), hint && h('p', { class: 'hint' }, hint));
    const d = dialog({
      title,
      body: form,
      onclose: () => resolve(answer),
      actions: [{ label: 'Cancel' }, { label: okLabel, kind: 'primary', run: () => { answer = input.value; } }],
    });
    input.focus();
    input.select();
  });
}

// ---- popup menus

let openMenuEl = null;

export function closeMenu() {
  if (openMenuEl) openMenuEl.remove();
  openMenuEl = null;
}

export function menu(anchor, items) {
  closeMenu();
  const el = h('div', { class: 'menu', role: 'menu' });
  for (const item of items) {
    if (!item) continue;
    if (item === '-') { add(el, h('hr', {})); continue; }
    if (item.node) { add(el, item.node); continue; }
    add(el, h('button', {
      type: 'button', role: 'menuitem', class: 'menu-item' + (item.danger ? ' danger' : ''),
      onclick: () => { if (!item.keepOpen) closeMenu(); item.run(); },
    }, item.icon ? icon(item.icon) : h('span', { class: 'icon' }), h('span', {}, item.label), item.checked ? icon('check', 'tick') : null));
  }
  add(document.body, el);
  const r = anchor.getBoundingClientRect();
  const w = el.offsetWidth, hgt = el.offsetHeight;
  let left = Math.min(r.left, window.innerWidth - w - 8);
  if (r.right - w > 8 && r.left + w > window.innerWidth - 8) left = r.right - w;
  let top = r.bottom + 4;
  if (top + hgt > window.innerHeight - 8) top = Math.max(8, r.top - hgt - 4);
  el.style.left = `${Math.max(8, left)}px`;
  el.style.top = `${top}px`;
  openMenuEl = el;
  const first = el.querySelector('button, input');
  if (first) first.focus();
  return el;
}

document.addEventListener('mousedown', (ev) => {
  if (openMenuEl && !openMenuEl.contains(ev.target)) closeMenu();
});
document.addEventListener('keydown', (ev) => {
  if (ev.key === 'Escape' && openMenuEl) { closeMenu(); ev.stopPropagation(); }
}, true);
window.addEventListener('resize', closeMenu);

// ---- formatting

const AVATAR_COLORS = ['#0f766e', '#b45309', '#7c3aed', '#be123c', '#1d4ed8', '#4d7c0f', '#a21caf', '#0e7490', '#c2410c', '#4338ca'];

export function initials(name) {
  const words = (name || '').trim().split(/\s+/).filter((w) => /[\p{L}\p{N}]/u.test(w));
  if (!words.length) return '?';
  const first = [...words[0]][0];
  const last = words.length > 1 ? [...words[words.length - 1]][0] : '';
  return (first + last).toUpperCase();
}

export function avatar(c, size = '') {
  const el = h('span', { class: `avatar ${size}`.trim(), 'aria-hidden': 'true' });
  if (c.hasPhoto && c.id) {
    add(el, h('img', { src: `/api/contacts/${c.id}/photo?v=${encodeURIComponent(c.etag || '')}`, alt: '', loading: 'lazy' }));
  } else {
    let hash = 0;
    for (const ch of c.name || '') hash = (hash * 31 + ch.codePointAt(0)) >>> 0;
    el.style.background = AVATAR_COLORS[hash % AVATAR_COLORS.length];
    el.textContent = initials(c.name);
  }
  return el;
}

// ---- the clock: 12 or 24 hours, from Settings → Appearance

let clock = 'auto';
export function setClock(value) { clock = value === '12' || value === '24' ? value : 'auto'; }

export function uses12() {
  if (clock !== 'auto') return clock === '12';
  return ['h11', 'h12'].includes(new Intl.DateTimeFormat(undefined, { hour: 'numeric' }).resolvedOptions().hourCycle);
}

const pad2 = (n) => String(n).padStart(2, '0');

/** A time of day as the person reads it: "14:30", or "2:30pm" ("2pm" when short). */
export function clockText(hours, minutes, { short = false } = {}) {
  if (!uses12()) return `${pad2(hours)}:${pad2(minutes)}`;
  const suffix = hours < 12 ? 'am' : 'pm';
  const h12 = hours % 12 || 12;
  return short && !minutes ? `${h12}${suffix}` : `${h12}:${pad2(minutes)}${suffix}`;
}

/** What someone typed as a time ("2:30pm", "14:30", "9", "930a") as "HH:MM", or null. */
export function parseClock(text) {
  const m = /^\s*(\d{1,2})(?:[:.h]?(\d{2}))?\s*(a|am|p|pm)?\.?\s*$/i.exec(text || '');
  if (!m) return null;
  let hours = Number(m[1]);
  const minutes = Number(m[2] || 0);
  const half = (m[3] || '').toLowerCase();
  if (minutes > 59 || hours > 24 || (half && (hours < 1 || hours > 12))) return null;
  if (half.startsWith('p') && hours < 12) hours += 12;
  if (half.startsWith('a') && hours === 12) hours = 0;
  if (hours === 24) hours = 0;
  return `${pad2(hours)}:${pad2(minutes)}`;
}

/**
 * A time field that follows the clock setting, as browsers' own do not:
 * type a time, or pick one from the list. `field.value` is "HH:MM", and a
 * "change" event fires when it changes.
 */
export function timeField(value, { label = 'Time', step = 15, onchange = null } = {}) {
  let current = parseClock(value) || '09:00';
  const input = h('input', { class: 'input time-field', type: 'text', 'aria-label': label, autocomplete: 'off', spellcheck: false, inputMode: 'text' });
  const list = h('div', { class: 'time-list', role: 'listbox', hidden: true });
  const wrap = h('div', { class: 'time-wrap' }, input, list);
  const show = () => { const [hh, mm] = current.split(':').map(Number); input.value = clockText(hh, mm); };
  const commit = (next) => {
    const changed = next && next !== current;
    if (next) current = next;
    show();
    if (changed) wrap.dispatchEvent(new Event('change'));
  };
  const draw = () => {
    clear(list);
    for (let m = 0; m < 1440; m += step) {
      const v = `${pad2(Math.floor(m / 60))}:${pad2(m % 60)}`;
      add(list, h('button', { type: 'button', role: 'option', class: `time-opt${v === current ? ' on' : ''}`, 'aria-selected': String(v === current), onmousedown: (ev) => { ev.preventDefault(); list.hidden = true; commit(v); } }, clockText(Math.floor(m / 60), m % 60)));
    }
    const on = list.querySelector('.on') || list.children[Math.floor((9 * 60) / step)];
    if (on) list.scrollTop = on.offsetTop - 60;
  };
  input.addEventListener('focus', () => { list.hidden = false; draw(); input.select(); });
  input.addEventListener('blur', () => {
    list.hidden = true;
    const typed = parseClock(input.value);
    if (!typed && input.value.trim()) toast(`"${input.value.trim()}" is not a time; it was left as it was.`, { error: true });
    commit(typed);
  });
  input.addEventListener('keydown', (ev) => { if (ev.key === 'Enter') { ev.preventDefault(); input.blur(); } if (ev.key === 'Escape') { list.hidden = true; } });
  Object.defineProperty(wrap, 'value', { get: () => current, set: (v) => { current = parseClock(v) || current; show(); } });
  if (onchange) wrap.addEventListener('change', onchange);
  show();
  return wrap;
}

export function when(ts, { time = true } = {}) {
  if (!ts) return 'never';
  const d = new Date(ts * 1000);
  const opts = { year: 'numeric', month: 'short', day: 'numeric' };
  if (time) Object.assign(opts, { hour: 'numeric', minute: '2-digit', hour12: uses12() });
  return d.toLocaleString(undefined, opts);
}

const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
export { MONTHS };

/** "1990-05-01" or "--05-01" as "May 1, 1990" / "May 1". Other text is shown as is. */
export function prettyDate(value) {
  const m = /^(\d{4}|-)-(\d{2})-(\d{2})$/.exec(value || '');
  if (!m) return value;
  const month = MONTHS[Number(m[2]) - 1];
  if (!month) return value;
  return m[1] === '-' ? `${month} ${Number(m[3])}` : `${month} ${Number(m[3])}, ${m[1]}`;
}

export function capital(s) {
  return s ? s[0].toUpperCase() + s.slice(1) : s;
}

export function download(url) {
  const a = h('a', { href: url, download: '' });
  add(document.body, a);
  a.click();
  a.remove();
}

export async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    // Clipboard access needs HTTPS; this older way works over plain HTTP.
    const ta = h('textarea', { value: text, class: 'offscreen' });
    add(document.body, ta);
    ta.select();
    document.execCommand('copy');
    ta.remove();
  }
  toast('Copied.', { ms: 2000 });
}
