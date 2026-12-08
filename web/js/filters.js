// Filters for the contact list: by label, kept for the browser tab's
// session so they survive opening a contact and coming back.

import { h, add, clear, icon, menu, button } from './dom.js';
import { state } from './app.js';

const NONE = '\u0000none'; // "contacts without any label"
const KEY = 'davit.filters';

function load() {
  try {
    const f = JSON.parse(sessionStorage.getItem(KEY) || '{}');
    return { labels: Array.isArray(f.labels) ? f.labels : [], labelMode: f.labelMode === 'all' ? 'all' : 'any' };
  } catch {
    return { labels: [], labelMode: 'any' };
  }
}

export const filters = load();

function save() {
  sessionStorage.setItem(KEY, JSON.stringify(filters));
}

/** Whether any filter is narrowing the list. */
export const filtering = () => filters.labels.length > 0;

export function clearFilters() {
  filters.labels = [];
  save();
}

const lower = (s) => s.toLowerCase();

/** The contacts in `list` that pass every filter. */
export function applyFilters(list) {
  // A label that no longer exists (renamed or deleted) is dropped.
  const known = new Set(state.labels.map(lower));
  const wanted = filters.labels.filter((l) => l === NONE || known.has(lower(l)));
  if (!wanted.length) return list;
  const named = wanted.filter((l) => l !== NONE).map(lower);
  const none = wanted.includes(NONE);
  return list.filter((c) => {
    const has = new Set(c.labels.map(lower));
    if (none && !has.size) return true;
    if (!named.length) return false;
    return filters.labelMode === 'all' ? named.every((l) => has.has(l)) : named.some((l) => has.has(l));
  });
}

/** The label picker: ticks apply at once, the menu stays open. */
function labelPicker(anchor, onChange) {
  const body = h('div', { class: 'filter-menu' });
  const draw = () => {
    const on = (l) => filters.labels.some((x) => lower(x) === lower(l));
    const toggle = (l) => {
      filters.labels = on(l) ? filters.labels.filter((x) => lower(x) !== lower(l)) : [...filters.labels, l];
      save();
      onChange();
      draw();
    };
    const mode = (m, text) => h('label', { class: 'filter-mode' },
      h('input', { type: 'radio', name: 'label-mode', checked: filters.labelMode === m, onchange: () => { filters.labelMode = m; save(); onChange(); } }), text);
    add(clear(body),
      h('div', { class: 'menu-title' }, 'Show contacts with'),
      h('div', { class: 'filter-modes' }, mode('any', 'any of these labels'), mode('all', 'all of them')),
      state.labels.map((l) => h('label', { class: 'filter-check' },
        h('input', { type: 'checkbox', checked: on(l), onchange: () => toggle(l) }), icon('label'), h('span', {}, l))),
      h('label', { class: 'filter-check' }, h('input', { type: 'checkbox', checked: on(NONE), onchange: () => toggle(NONE) }), h('span', { class: 'icon' }), h('span', {}, 'No label')),
      filters.labels.length ? h('div', { class: 'filter-foot' }, button('Clear', () => { filters.labels = []; save(); onChange(); draw(); }, { kind: 'text' })) : null);
  };
  draw();
  menu(anchor, [{ node: body }]);
}

/** The bar above the list. `onChange` redraws the list. */
export function filterBar(onChange) {
  const names = filters.labels.map((l) => (l === NONE ? 'No label' : l));
  const labelText = names.length ? (names.length > 2 ? `${names.length} labels` : names.join(filters.labelMode === 'all' ? ' + ' : ', ')) : 'Labels';
  return h('div', { class: 'filterbar', role: 'toolbar', 'aria-label': 'Filters' },
    h('button', {
      type: 'button', class: 'filter-btn' + (names.length ? ' active' : ''), title: 'Filter by label', 'aria-haspopup': 'true',
      onclick: (ev) => labelPicker(ev.currentTarget, onChange),
    }, icon('label'), h('span', {}, labelText), icon('down', 'small')),
    filtering() ? button('Clear filters', () => { clearFilters(); onChange(); }, { kind: 'text' }) : null);
}
