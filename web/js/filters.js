// Filters for the contact list: by label, and conditions on any field
// ("Email contains gmail", "Birthday isn't empty"). Kept for the browser
// tab's session so they survive opening a contact and coming back, or,
// with "Keep filters", saved with the account so they are there next time.

import { put } from './api.js';
import { h, add, clear, icon, menu, closeMenu, button, iconButton, prettyDate, showError } from './dom.js';
import { state, setting } from './app.js';

const NONE = '\u0000none'; // "contacts without any label"
const KEY = 'davit.filters';

// The fields a condition can test. `get` gives a contact's values for the
// field as a list; `extra` holds what the server indexes for the list.
const ex = (key) => (c) => {
  const v = c.extra && c.extra[key];
  return Array.isArray(v) ? v : v ? [v] : [];
};
const one = (v) => (v ? [v] : []);
const withDates = (get) => (c) => get(c).flatMap((d) => [d, prettyDate(d)]);
export const FIELDS = {
  name: { label: 'Display name', get: (c) => one(c.name) },
  given: { label: 'First name', get: ex('given') },
  middle: { label: 'Middle name', get: ex('middle') },
  family: { label: 'Last name', get: ex('family') },
  prefix: { label: 'Prefix', get: ex('prefix') },
  suffix: { label: 'Suffix', get: ex('suffix') },
  nickname: { label: 'Nickname', get: ex('nickname') },
  phonetic: { label: 'Phonetic name', get: ex('phonetic') },
  email: { label: 'Email', get: (c) => c.emails },
  phone: { label: 'Phone', get: (c) => c.phones, digits: true },
  company: { label: 'Company', get: (c) => one(c.org) },
  title: { label: 'Job title', get: (c) => one(c.title) },
  department: { label: 'Department', get: ex('department') },
  address: { label: 'Address', get: ex('address') },
  city: { label: 'City', get: ex('city') },
  region: { label: 'State or province', get: ex('region') },
  postcode: { label: 'Postal code', get: ex('postcode') },
  country: { label: 'Country', get: ex('country') },
  birthday: { label: 'Birthday', get: withDates(ex('birthday')) },
  dates: { label: 'Birthday and dates', get: withDates(ex('dates')) },
  website: { label: 'Website', get: ex('website') },
  chat: { label: 'Chat', get: ex('chat') },
  related: { label: 'Related people', get: ex('related') },
  custom: { label: 'Custom fields', get: ex('custom') },
  notes: { label: 'Notes', get: ex('notes') },
  starred: { label: 'Starred', flag: (c) => c.starred },
  photo: { label: 'Photo', flag: (c) => c.hasPhoto },
};

export const OPS = {
  contains: { label: 'contains', value: true },
  excludes: { label: "doesn't contain", value: true },
  is: { label: 'is', value: true },
  starts: { label: 'starts with', value: true },
  empty: { label: 'is empty' },
  filled: { label: "isn't empty" },
};
const FLAG_OPS = { yes: { label: 'yes' }, no: { label: 'no' } };
const opsFor = (field) => (FIELDS[field]?.flag ? FLAG_OPS : OPS);

/** Filters as stored, checked: anything unknown is dropped. */
function tidy(f) {
  const o = f && typeof f === 'object' ? f : {};
  const conditions = Array.isArray(o.conditions)
    ? o.conditions.filter((c) => c && FIELDS[c.field] && opsFor(c.field)[c.op]).map((c) => ({ field: c.field, op: c.op, value: String(c.value || '') }))
    : [];
  return { labels: Array.isArray(o.labels) ? o.labels.map(String) : [], labelMode: o.labelMode === 'all' ? 'all' : 'any', conditions };
}

function load() {
  try {
    return tidy(JSON.parse(sessionStorage.getItem(KEY) || '{}'));
  } catch {
    return tidy({});
  }
}

export const filters = load();

const keeping = () => setting('keepFilters', false) === true;

/** Once signed in: kept filters come from the account. */
export function initFilters() {
  if (keeping()) Object.assign(filters, tidy(setting('filters', {})));
}

// Saved with the account without redrawing the page, which the filter
// controls do themselves.
async function saveToAccount(patch) {
  Object.assign(state.session.settings, patch);
  try {
    await put('/account', { settings: state.session.settings });
  } catch (e) { showError(e); }
}

function save() {
  sessionStorage.setItem(KEY, JSON.stringify(filters));
  if (keeping()) saveToAccount({ filters: tidy(filters) });
}

function setKeep(on) {
  saveToAccount(on ? { keepFilters: true, filters: tidy(filters) } : { keepFilters: false, filters: null });
}

/** Whether any filter is narrowing the list. */
export const filtering = () => filters.labels.length > 0 || filters.conditions.length > 0;

export function clearFilters() {
  filters.labels = [];
  filters.conditions = [];
  save();
}

const lower = (s) => s.toLowerCase();
// Case and accents do not matter: "jose" finds "José".
const fold = (s) => String(s).normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().trim();
const digitsOf = (s) => String(s).replace(/\D/g, '');

/** Whether contact `c` passes one condition. */
function passes(c, { field, op, value }) {
  const f = FIELDS[field];
  if (f.flag) return op === 'yes' ? !!f.flag(c) : !f.flag(c);
  const vals = f.get(c).map(String).filter((v) => v.trim());
  if (op === 'empty') return !vals.length;
  if (op === 'filled') return vals.length > 0;
  const q = fold(value);
  if (!q) return true;
  // Phone numbers compare by their digits when the search has some.
  const byDigits = f.digits && digitsOf(value).length >= 3;
  const norm = byDigits ? digitsOf : fold;
  const want = byDigits ? digitsOf(value) : q;
  const test = {
    contains: (v) => norm(v).includes(want),
    excludes: (v) => norm(v).includes(want),
    is: (v) => norm(v) === want,
    starts: (v) => norm(v).startsWith(want),
  }[op];
  const hit = vals.some(test);
  return op === 'excludes' ? !hit : hit;
}

/** "Email contains gmail", for a chip. */
function describe({ field, op, value }) {
  const f = FIELDS[field];
  if (f.flag) return op === 'yes' ? f.label : `Not ${f.label.toLowerCase()}`;
  return `${f.label} ${OPS[op].label}${OPS[op].value ? ` "${value}"` : ''}`;
}

/** The contacts in `list` that pass every filter. */
export function applyFilters(list) {
  if (filters.conditions.length) list = list.filter((c) => filters.conditions.every((k) => passes(c, k)));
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
      h('label', { class: 'filter-check filter-keep' },
        h('input', { type: 'checkbox', checked: keeping(), onchange: (ev) => { setKeep(ev.target.checked); onChange(); } }), icon('keep'),
        h('span', {}, 'Keep filters next time')),
      filters.labels.length ? h('div', { class: 'filter-foot' }, button('Clear', () => { filters.labels = []; save(); onChange(); draw(); }, { kind: 'text' })) : null);
  };
  draw();
  menu(anchor, [{ node: body }]);
}

/** The form for a new condition, or for changing condition `at`. */
function conditionForm(anchor, onChange, at = -1) {
  const cur = at >= 0 ? filters.conditions[at] : { field: 'email', op: 'contains', value: '' };
  const field = h('select', { class: 'input', 'aria-label': 'Field' },
    Object.entries(FIELDS).map(([k, f]) => h('option', { value: k, selected: k === cur.field }, f.label)));
  const op = h('select', { class: 'input', 'aria-label': 'Condition' });
  const value = h('input', { class: 'input', placeholder: 'Text', 'aria-label': 'Text', value: cur.value || '', autocomplete: 'off' });
  const fillOps = (keep) => {
    const ops = opsFor(field.value);
    clear(op);
    add(op, Object.entries(ops).map(([k, o]) => h('option', { value: k, selected: k === keep }, o.label)));
    value.hidden = !(ops[op.value] && ops[op.value].value);
  };
  field.addEventListener('change', () => { fillOps(op.value); });
  op.addEventListener('change', () => { value.hidden = !opsFor(field.value)[op.value].value; if (!value.hidden) value.focus(); });
  fillOps(cur.op);
  const submit = (ev) => {
    ev.preventDefault();
    const c = { field: field.value, op: op.value, value: value.hidden ? '' : value.value.trim() };
    if (opsFor(c.field)[c.op].value && !c.value) { value.focus(); return; }
    if (at >= 0) filters.conditions[at] = c; else filters.conditions.push(c);
    save();
    closeMenu();
    onChange();
  };
  const form = h('form', { class: 'filter-form', onsubmit: submit },
    h('div', { class: 'menu-title' }, at >= 0 ? 'Change filter' : 'Add a filter'),
    field, op, value,
    h('div', { class: 'filter-foot' },
      at >= 0 ? button('Remove', () => { filters.conditions.splice(at, 1); save(); closeMenu(); onChange(); }, { kind: 'text' }) : null,
      button(at >= 0 ? 'Apply' : 'Add', null, { type: 'submit', kind: 'primary' })));
  menu(anchor, [{ node: form }]);
  (value.hidden ? field : value).focus();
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
    filters.conditions.map((c, i) => h('span', { class: 'filter-chip' },
      h('button', { type: 'button', class: 'filter-chip-text', title: 'Change this filter', onclick: (ev) => conditionForm(ev.currentTarget, onChange, i) }, describe(c)),
      iconButton('x', `Remove filter: ${describe(c)}`, () => { filters.conditions.splice(i, 1); save(); onChange(); }))),
    h('button', { type: 'button', class: 'filter-btn', title: 'Filter by any field', onclick: (ev) => conditionForm(ev.currentTarget, onChange) },
      icon('filter'), h('span', {}, filters.conditions.length ? 'Add filter' : 'Filter')),
    filtering() || keeping() ? iconButton('keep', keeping() ? 'Filters are kept for next time: click to stop' : 'Keep these filters for next time',
      () => { setKeep(!keeping()); onChange(); }, 'filter-pin' + (keeping() ? ' on' : '')) : null,
    filtering() ? button('Clear filters', () => { clearFilters(); onChange(); }, { kind: 'text' }) : null);
}
