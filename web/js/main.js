// The page frame (top bar, sidebar), routing, and the contact list.

import { post } from './api.js';
import {
  h, add, clear, icon, iconButton, button, menu, showError, avatar, dialog, confirmDialog, promptDialog, prettyDate, when,
} from './dom.js';
import {
  state, onChange, go, loadSession, loadContacts, chooseBook, sorted, labelCount, removeContacts, setStar,
  labelMenu, exportContacts, moveContacts, mergeContacts, createLabel, bookPath, emptyState, saveSettings, setting, meContact, applyAccent,
  back, remember,
} from './app.js';
import { showLogin } from './login.js';
import { showDetail, stepContact } from './detail.js';
import { showEditor, editorIsDirty } from './edit.js';
import { showMerge, showTrash, importDialog } from './pages.js';
import { showSettings, appOfTab } from './settings.js';
import { showCalendar, parseCalendarRoute, renderCalendarSide, calendarKey, refreshCalendar, closePopover, calendarHome } from './calendar.js';
import { showEventEditor, calEditorIsDirty } from './calendit.js';
import { startNotifier } from './notify.js';
import { filterBar, applyFilters, filtering, clearFilters, initFilters } from './filters.js';

const root = document.getElementById('app');
let mainEl, sideEl, searchEl, accountEl;
let route = { name: 'list' };
let cursor = -1;        // keyboard position in the list
let anchor = -1;        // row index a shift-click range starts from
let depth = -1;         // Davit pages behind the current one (see canGoBack)

function applyTheme() {
  const t = localStorage.getItem('davit.theme') || 'system';
  if (t === 'system') delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = t;
}
applyTheme();
window.addEventListener('davit:theme', applyTheme);

function parseRoute() {
  const parts = location.hash.replace(/^#\/?/, '').split('/').map(decodeURIComponent);
  switch (parts[0]) {
    case 'c': return parts[2] === 'edit' ? { name: 'edit', id: Number(parts[1]) } : { name: 'detail', id: Number(parts[1]) };
    case 'new': return { name: 'edit', id: null };
    case 'label': return { name: 'list', label: parts.slice(1).join('/') };
    case 'starred': return { name: 'list', starred: true };
    case 'merge': return { name: 'merge' };
    case 'trash': return { name: 'trash' };
    case 'settings': return { name: 'settings', tab: parts[1] || 'account' };
    case 'calendar': return parseCalendarRoute(parts);
    default: return { name: 'list' };
  }
}

// ---------------------------------------------------------------- frame

function frame() {
  searchEl = h('input', {
    type: 'search', class: 'search-input', placeholder: 'Search contacts', 'aria-label': 'Search contacts',
    autocomplete: 'off', spellcheck: false,
    oninput: () => {
      state.query = searchEl.value;
      anchor = -1;
      if (route.name !== 'list') go('#/'); else renderMain();
    },
  });
  const top = h('header', { class: 'topbar' },
    iconButton('menu', 'Menu', () => document.body.classList.toggle('nav-open'), 'nav-toggle'),
    h('a', { class: 'brand', href: '#/' }, h('img', { src: '/favicon.svg', alt: '' }), h('span', {}, 'Davit')),
    h('nav', { class: 'apps', 'aria-label': 'Apps' },
      h('a', { class: 'app-link contacts', href: '#/', title: 'Contacts' }, icon('users'), h('span', {}, 'Contacts')),
      h('a', { class: 'app-link calendar', href: '#/calendar', title: 'Calendar', onclick: (ev) => { ev.preventDefault(); go(calendarHome()); } }, icon('calendar'), h('span', {}, 'Calendar'))),
    h('div', { class: 'search' }, icon('search'), searchEl),
    h('div', { class: 'topbar-end' },
      iconButton('settings', 'Settings', () => go(inCalendar() ? '#/settings/calendar' : '#/settings/account')),
      accountEl = h('button', { class: 'account', type: 'button', title: 'Account', onclick: accountMenu }),
    ));
  renderAccount();
  sideEl = h('nav', { class: 'sidebar', 'aria-label': 'Sections' });
  mainEl = h('main', { class: 'main', tabIndex: -1, onscroll: rememberScroll });
  const scrim = h('div', { class: 'scrim', onclick: () => document.body.classList.remove('nav-open') });
  add(clear(root), top, h('div', { class: 'layout' }, sideEl, scrim, mainEl));
}

// The picture in the corner: the person's own contact if they marked one,
// otherwise their initials.
function renderAccount() {
  const u = state.session.user;
  const me = meContact();
  add(clear(accountEl), avatar(me && me.hasPhoto ? me : { name: u.displayName || u.username }, 'small'));
}

function accountMenu(ev) {
  const u = state.session.user;
  menu(ev.currentTarget, [
    { node: h('div', { class: 'menu-title' }, u.displayName || u.username) },
    { label: 'Settings', icon: 'settings', run: () => go('#/settings') },
    { label: 'Sync with a phone', icon: 'sync', run: () => go('#/settings/sync') },
    { label: 'Keyboard shortcuts', icon: 'key', run: shortcutsDialog },
    '-',
    { label: 'Sign out', icon: 'logout', run: async () => { try { await post('/logout'); } catch { /* signed out anyway */ } location.reload(); } },
  ]);
}

// A contact created while looking at a label starts with that label.
function newContact() {
  sessionStorage.setItem('davit.from', location.hash);
  go('#/new');
}

function navItem(hash, iconName, label, count, active, extra) {
  return h('a', { class: 'nav-item' + (active ? ' active' : ''), href: hash, onclick: () => document.body.classList.remove('nav-open') },
    icon(iconName), h('span', { class: 'nav-label' }, label),
    count !== null && count !== undefined && count !== '' ? h('span', { class: 'nav-count' }, count) : null, extra || null);
}

// Which app the page belongs to: shared settings stay in the app they were
// opened from.
let lastApp = 'contacts';
const inCalendar = () => {
  if (route.name === 'calendar' || route.name === 'cal-edit') return true;
  if (route.name === 'settings') {
    const group = appOfTab(route.tab);
    return group === 'Calendar' || (group !== 'Contacts' && lastApp === 'calendar');
  }
  return false;
};

function renderSide() {
  if (inCalendar()) { renderCalendarSide(sideEl); return; }
  const books = state.session.books;
  clear(sideEl);
  add(sideEl, h('button', { class: 'create', type: 'button', onclick: newContact }, icon('plus'), 'Create contact'));
  if (books.length > 1) {
    add(sideEl, h('label', { class: 'book-pick' }, h('span', { class: 'sr' }, 'Address book'),
      h('select', { onchange: (ev) => { chooseBook(Number(ev.target.value)); go('#/'); } },
        books.map((b) => h('option', { value: b.id, selected: b.id === state.bookId }, b.name)))));
  }
  const isList = route.name === 'list';
  const starred = state.contacts.filter((c) => c.starred).length;
  add(sideEl, 
    navItem('#/', 'user', 'Contacts', state.loaded ? state.contacts.length : '', isList && !route.label && !route.starred),
    navItem('#/starred', 'star', 'Starred', starred || '', isList && route.starred),
    h('div', { class: 'nav-head' }, 'Fix and manage'),
    navItem('#/merge', 'merge', 'Merge and fix', null, route.name === 'merge'),
    h('button', { class: 'nav-item', type: 'button', onclick: () => importDialog() }, icon('upload'), h('span', { class: 'nav-label' }, 'Import')),
    h('button', { class: 'nav-item', type: 'button', onclick: () => exportContacts() }, icon('download'), h('span', { class: 'nav-label' }, 'Export')),
    navItem('#/trash', 'trash', 'Trash', state.trash || '', route.name === 'trash'),
    h('div', { class: 'nav-head' }, 'Labels', iconButton('plus', 'Create label', createLabel)),
  );
  for (const l of state.labels) {
    const more = iconButton('more', `Options for ${l}`, (ev) => {
      ev.preventDefault();
      ev.stopPropagation();
      menu(ev.currentTarget, [
        { label: 'Rename', icon: 'edit', run: () => renameLabel(l) },
        { label: 'Export', icon: 'download', run: () => { location.href = `/api${bookPath()}/export?label=${encodeURIComponent(l)}`; } },
        { label: 'Delete label', icon: 'trash', danger: true, run: () => deleteLabel(l) },
      ]);
    }, 'nav-more');
    add(sideEl, navItem(`#/label/${encodeURIComponent(l)}`, 'label', l, labelCount(l) || '',
      isList && route.label && route.label.toLowerCase() === l.toLowerCase(), more));
  }
  if (!state.labels.length) add(sideEl, h('p', { class: 'nav-hint' }, 'Labels group contacts, like "Family" or "Work".'));
}

async function renameLabel(label) {
  const name = await promptDialog('Rename label', 'Name', label);
  if (!name || name.trim() === label) return;
  try {
    const res = await post(`${bookPath()}/labels/rename`, { from: label, to: name });
    await loadContacts();
    if (route.label === label) go(`#/label/${encodeURIComponent(res.name)}`);
  } catch (e) { showError(e); }
}

async function deleteLabel(label) {
  const n = labelCount(label);
  const ok = await confirmDialog('Delete label', `Delete the label "${label}"? ${n ? `Its ${n} contact${n === 1 ? ' stays' : 's stay'}; only the label is removed.` : ''}`, 'Delete', { danger: true });
  if (!ok) return;
  try {
    await post(`${bookPath()}/labels/delete`, { name: label });
    await loadContacts();
    if (route.label === label) go('#/');
  } catch (e) { showError(e); }
}

// ----------------------------------------------------------------- list

// How many the page would list without the filters bar.
function unfiltered() {
  let list = state.contacts;
  if (route.label) list = list.filter((c) => c.labels.some((x) => x.toLowerCase() === route.label.toLowerCase()));
  if (route.starred) list = list.filter((c) => c.starred);
  return list.length;
}

function visibleContacts() {
  let list = state.contacts;
  if (route.label) {
    const l = route.label.toLowerCase();
    list = list.filter((c) => c.labels.some((x) => x.toLowerCase() === l));
  }
  if (route.starred) list = list.filter((c) => c.starred);
  list = applyFilters(list);
  const words = state.query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length) {
    list = list.filter((c) => {
      const hay = `${c.search} ${c.labels.join(' ').toLowerCase()}`;
      const digits = hay.replace(/[^\d]/g, '');
      return words.every((w) => hay.includes(w) || (/^[\d+()\s-]{3,}$/.test(w) && digits.includes(w.replace(/[^\d]/g, ''))));
    });
  }
  return sorted(list);
}

// ----------------------------------------------------------- columns

// The columns the list can show after the name, in the order offered.
// `x` reads the extra fields the server indexes for the list.
const x = (key) => (c) => {
  const v = c.extra && c.extra[key];
  return Array.isArray(v) ? v.join(', ') : v || '';
};
const COLUMNS = {
  email: { label: 'Email', width: 2, value: (c) => c.emails[0] || '' },
  emails: { label: 'All emails', width: 2.4, value: (c) => c.emails.join(', ') },
  phone: { label: 'Phone', width: 1.3, value: (c) => c.phones[0] || '' },
  phones: { label: 'All phones', width: 2, value: (c) => c.phones.join(', ') },
  job: { label: 'Job title and company', width: 1.7, value: (c) => [c.title, c.org].filter(Boolean).join(', ') },
  company: { label: 'Company', width: 1.4, value: (c) => c.org },
  title: { label: 'Job title', width: 1.4, value: (c) => c.title },
  department: { label: 'Department', width: 1.3, value: x('department') },
  labels: { label: 'Labels', width: 1.4, value: null },
  nickname: { label: 'Nickname', width: 1.1, value: x('nickname') },
  birthday: { label: 'Birthday', width: 1.5, value: (c) => (x('birthday')(c) ? prettyDate(x('birthday')(c)) : '') },
  address: { label: 'Address', width: 2.2, value: x('address') },
  city: { label: 'City', width: 1.1, value: x('city') },
  country: { label: 'Country', width: 1.1, value: x('country') },
  website: { label: 'Website', width: 1.6, value: x('website') },
  related: { label: 'Related person', width: 1.3, value: x('related') },
  notes: { label: 'Notes', width: 2.2, value: x('notes') },
  modified: { label: 'Last changed', width: 1.2, value: (c) => (c.modified ? when(c.modified, { time: false }) : '') },
};
const DEFAULT_COLUMNS = ['email', 'phone', 'job', 'labels'];

function columns() {
  const chosen = setting('columns', DEFAULT_COLUMNS);
  return Array.isArray(chosen) ? chosen.filter((k) => COLUMNS[k]) : DEFAULT_COLUMNS;
}

// Narrower windows show only the first three, then the first two.
function setGrid(list, cols) {
  const tmpl = (n) => ['minmax(180px, 2.2fr)', ...cols.slice(0, n).map((k) => `minmax(0, ${COLUMNS[k].width}fr)`), '116px'].join(' ');
  list.style.setProperty('--cols', tmpl(cols.length));
  list.style.setProperty('--cols-mid', tmpl(3));
  list.style.setProperty('--cols-narrow', tmpl(2));
}

function cell(c, key, pos) {
  const col = COLUMNS[key];
  const cls = `cell col col-${key}${pos >= 3 ? ' late' : ''}${pos >= 2 ? ' later' : ''}`;
  if (key === 'labels') {
    return h('div', { class: cls }, c.labels.slice(0, 3).map((l) => h('span', { class: 'chip' }, l)), c.labels.length > 3 ? h('span', { class: 'chip' }, `+${c.labels.length - 3}`) : null);
  }
  const v = col.value(c);
  return h('div', { class: cls, title: v || null }, v);
}

/** Choose and order the list's columns; saved with the account. */
function columnsDialog() {
  const order = [...columns(), ...Object.keys(COLUMNS).filter((k) => !columns().includes(k))];
  const on = new Set(columns());
  const list = h('div', { class: 'col-pick' });
  const draw = () => {
    clear(list);
    order.forEach((k, i) => {
      const box = h('input', { type: 'checkbox', checked: on.has(k), onchange: () => { if (box.checked) on.add(k); else on.delete(k); } });
      add(list, h('div', { class: 'col-pick-row' },
        h('label', { class: 'grow' }, box, h('span', {}, COLUMNS[k].label)),
        iconButton('down', `Move ${COLUMNS[k].label} up`, () => { if (i > 0) { [order[i - 1], order[i]] = [order[i], order[i - 1]]; draw(); list.querySelectorAll('.col-up')[i - 1]?.focus(); } }, 'col-up'),
        iconButton('down', `Move ${COLUMNS[k].label} down`, () => { if (i < order.length - 1) { [order[i + 1], order[i]] = [order[i], order[i + 1]]; draw(); list.querySelectorAll('.col-down')[i + 1]?.focus(); } }, 'col-down')));
    });
  };
  draw();
  dialog({
    title: 'Columns',
    body: [h('p', { class: 'hint' }, 'Choose what the list shows beside each name, and in what order. Narrow windows show the first three, then the first two.'), list],
    actions: [
      { label: 'Reset', run: () => { order.splice(0, order.length, ...DEFAULT_COLUMNS, ...Object.keys(COLUMNS).filter((k) => !DEFAULT_COLUMNS.includes(k))); on.clear(); DEFAULT_COLUMNS.forEach((k) => on.add(k)); draw(); return false; } },
      { label: 'Cancel' },
      { label: 'Save', kind: 'primary', run: () => { saveSettings({ columns: order.filter((k) => on.has(k)) }); return true; } },
    ],
  });
}

let shown = []; // the rows on screen, in order

// The list's history entry remembers where it was scrolled to and which
// row was opened, so coming Back lands on the same row.
function leaveList(index) {
  if (route.name === 'list') remember({ listScroll: mainEl.scrollTop, listRow: index });
}

function restoreListPlace() {
  const st = history.state || {};
  mainEl.scrollTop = st.listScroll || 0;
  const rows = [...mainEl.querySelectorAll('.row[data-id]')];
  let r = Number.isInteger(st.listRow) ? rows[st.listRow] : null;
  // After stepping through contacts with previous and next, land on the
  // last one seen (in the full list, if it is also starred).
  const seen = state.lastViewed;
  if (seen && (!r || Number(r.dataset.id) !== seen)) r = rows.filter((x) => Number(x.dataset.id) === seen).pop() || r;
  if (!r) return;
  cursor = rows.indexOf(r);
  r.focus({ preventScroll: true });
  const box = r.getBoundingClientRect(), view = mainEl.getBoundingClientRect();
  if (box.top < view.top + 48 || box.bottom > view.bottom) r.scrollIntoView({ block: 'center' });
}

let scrollTimer = 0;
function rememberScroll() {
  clearTimeout(scrollTimer);
  const at = location.hash;
  scrollTimer = setTimeout(() => { if (route.name === 'list' && location.hash === at) remember({ listScroll: mainEl.scrollTop }); }, 200);
}

function row(c, index) {
  const selected = state.selected.has(c.id);
  // Shift-click gives every row between the last one clicked and this one
  // the state this row is about to take. Rows are counted by position, as
  // a starred contact is listed twice.
  const toggle = (ev) => {
    ev.stopPropagation();
    ev.preventDefault();
    const on = !selected;
    if (ev.shiftKey && anchor >= 0 && anchor < shown.length) {
      const [lo, hi] = [Math.min(anchor, index), Math.max(anchor, index)];
      for (let i = lo; i <= hi; i++) {
        if (on) state.selected.add(shown[i].id); else state.selected.delete(shown[i].id);
      }
    } else if (on) state.selected.add(c.id);
    else state.selected.delete(c.id);
    anchor = index;
    cursor = index;
    renderMain({ keepScroll: true });
  };
  const open = (edit) => { leaveList(index); go(`#/c/${c.id}${edit ? '/edit' : ''}`); };
  const el = h('div', {
    class: 'row' + (selected ? ' selected' : ''), role: 'row', tabIndex: 0, 'data-id': c.id,
    onmousedown: (ev) => { if (ev.shiftKey) ev.preventDefault(); },
    onclick: (ev) => { if (ev.ctrlKey || ev.metaKey || ev.shiftKey) toggle(ev); else open(false); },
    onkeydown: (ev) => { if (ev.key === 'Enter') open(false); },
  },
  h('div', { class: 'cell name' },
    h('span', { class: 'pick', onclick: toggle, title: selected ? 'Deselect' : 'Select', role: 'checkbox', 'aria-checked': String(selected) },
      avatar(c), h('span', { class: 'tick' }, icon('check'))),
    h('span', { class: 'name-text' }, c.name || '(No name)')),
  columns().map((k, pos) => cell(c, k, pos)),
  h('div', { class: 'cell acts' },
    iconButton('star', c.starred ? 'Remove star' : 'Star', (ev) => { ev.stopPropagation(); setStar([c.id], !c.starred); }, c.starred ? 'starred' : 'unstarred'),
    iconButton('edit', 'Edit', (ev) => { ev.stopPropagation(); open(true); }, 'hover-only'),
    iconButton('more', 'More', (ev) => {
      ev.stopPropagation();
      const b = ev.currentTarget;
      menu(b, [
        { label: 'Labels', icon: 'label', run: () => labelMenu(b, [c.id]) },
        { label: 'Export', icon: 'download', run: () => exportContacts([c.id]) },
        state.session.books.length > 1 ? { label: 'Move to…', icon: 'move', run: () => moveContacts(b, [c.id]) } : null,
        '-',
        { label: 'Delete', icon: 'trash', danger: true, run: () => removeContacts([c.id]) },
      ]);
    }, 'hover-only')),
  );
  return el;
}

function selectionBar(list) {
  const ids = [...state.selected];
  const all = list.length && list.every((c) => state.selected.has(c.id));
  return h('div', { class: 'selbar', role: 'toolbar', 'aria-label': 'Selected contacts' },
    iconButton('x', 'Clear selection', () => { state.selected.clear(); renderMain({ keepScroll: true }); }),
    h('strong', {}, `${ids.length} selected`),
    button(all ? 'Select none' : 'Select all', () => {
      if (all) state.selected.clear(); else list.forEach((c) => state.selected.add(c.id));
      renderMain({ keepScroll: true });
    }, { kind: 'text' }),
    h('span', { class: 'grow' }),
    iconButton('label', 'Labels', (ev) => labelMenu(ev.currentTarget, ids)),
    ids.length > 1 ? iconButton('merge', 'Merge', () => mergeContacts(ids, (id) => go(`#/c/${id}`))) : null,
    iconButton('star', 'Star', () => setStar(ids, true)),
    iconButton('download', 'Export', () => exportContacts(ids)),
    state.session.books.length > 1 ? iconButton('move', 'Move to another address book', (ev) => moveContacts(ev.currentTarget, ids)) : null,
    iconButton('trash', 'Delete', () => removeContacts(ids)),
  );
}

// The strip of letters down the right edge: "#", A to Z, and any other
// letters the list uses. A letter nobody has is dimmed and jumps to the
// next one that exists.
function jumpStrip(firstRow) {
  const latin = [...'ABCDEFGHIJKLMNOPQRSTUVWXYZ'];
  const others = [...firstRow.keys()].filter((l) => l !== '#' && !latin.includes(l));
  const letters = ['#', ...[...latin, ...others].sort(new Intl.Collator(undefined, { sensitivity: 'base' }).compare)];
  const inner = h('div', { class: 'jump-inner' });
  letters.forEach((l, n) => {
    const target = firstRow.get(l) || letters.slice(n + 1).map((x) => firstRow.get(x)).find(Boolean);
    add(inner, h('button', {
      type: 'button', class: firstRow.has(l) ? '' : 'none', 'aria-label': l === '#' ? 'Jump to numbers and symbols' : `Jump to ${l}`,
      onclick: () => {
        if (!target) { mainEl.scrollTop = mainEl.scrollHeight; return; }
        target.scrollIntoView({ block: 'start' });
        target.focus({ preventScroll: true });
        cursor = [...mainEl.querySelectorAll('.row[data-id]')].indexOf(target);
      },
    }, l));
  });
  return h('nav', { class: 'jump', 'aria-label': 'Jump to a letter' }, inner);
}

function renderList() {
  const list = visibleContacts();
  const title = route.label ? route.label : route.starred ? 'Starred' : 'Contacts';
  document.title = `${title} · Davit`;
  const bar = state.loaded && (state.contacts.length || filtering()) ? filterBar(() => { anchor = -1; renderMain({ keepScroll: true }); }) : null;
  const head = state.selected.size
    ? selectionBar(list)
    : h('div', { class: 'list-head' },
      h('h1', {}, title, h('span', { class: 'count' }, state.loaded ? (filtering() ? ` (${list.length} of ${unfiltered()})` : ` (${list.length})`) : '')),
      h('span', { class: 'grow' }),
      iconButton('more', 'List options', (ev) => menu(ev.currentTarget, [
        { node: h('div', { class: 'menu-title' }, 'Sort by') },
        { label: 'First name', checked: setting('sort', 'given') === 'given', run: () => saveSettings({ sort: 'given' }) },
        { label: 'Last name', checked: setting('sort', 'given') === 'family', run: () => saveSettings({ sort: 'family' }) },
        '-',
        { label: 'Choose columns…', icon: 'settings', run: columnsDialog },
        { label: 'Export these contacts', icon: 'download', run: () => exportContacts(route.label || route.starred || state.query || filtering() ? list.map((c) => c.id) : null) },
        { label: 'Refresh', icon: 'sync', run: () => loadContacts() },
      ])));
  const body = h('div', { class: 'list', role: 'table', 'aria-label': title });
  let jump = null;
  if (!state.loaded) {
    add(body, h('p', { class: 'loading' }, 'Loading…'));
  } else if (!list.length) {
    if (filtering()) add(body, emptyState('filter', 'No contacts match these filters', 'Change or clear the filters to see more.',
      button('Clear filters', () => { clearFilters(); renderMain(); }, { kind: 'primary' })));
    else if (state.query) add(body, emptyState('search', 'No matches', `Nothing matches "${state.query}".`));
    else if (route.label) add(body, emptyState('label', 'No contacts with this label', 'Select contacts in the list and use the label button to add them.'));
    else if (route.starred) add(body, emptyState('star', 'No starred contacts', 'Star the people you reach for most; they are listed first.'));
    else add(body, emptyState('users', 'No contacts yet', 'Create your first contact, import a vCard file, or connect a phone and let it sync.',
      h('div', { class: 'empty-actions' }, button('Create contact', () => go('#/new'), { kind: 'primary', icon: 'plus' }),
        button('Import', () => importDialog(), { icon: 'upload' }), button('Connect a phone', () => go('#/settings/sync'), { icon: 'sync' }))));
  } else {
    const cols = columns();
    body.classList.add('columns');
    setGrid(body, cols);
    add(body, h('div', { class: 'row cols', role: 'row' },
      h('div', { class: 'cell name' }, 'Name'),
      cols.map((k, pos) => h('div', { class: `cell col col-${k}${pos >= 3 ? ' late' : ''}${pos >= 2 ? ' later' : ''}` }, COLUMNS[k].label)),
      h('div', { class: 'cell acts' }, iconButton('settings', 'Choose columns', columnsDialog, 'col-choose'))));
    // Starred contacts lead the full list, as a section of their own.
    const split = !state.query && !route.label && !route.starred && !filtering();
    const stars = split ? list.filter((c) => c.starred) : [];
    shown = split ? [...stars, ...list] : list;
    // The contact page's previous and next follow this order, each once.
    state.order = [...new Set(shown.map((c) => c.id))];
    let i = 0;
    if (stars.length) {
      add(body, h('div', { class: 'section' }, `Starred (${stars.length})`));
      for (const c of stars) add(body, row(c, i++));
      add(body, h('div', { class: 'section' }, `Contacts (${list.length})`));
    }
    // The first row of each letter is marked, and the strip on the right
    // jumps to it. Digits and symbols share "#"; accents fold into their
    // base letter so "É" files under "E", as the sort order does.
    const key = setting('sort', 'given') === 'family' ? 'sortFamily' : 'sortGiven';
    const firstRow = new Map();
    for (const c of list) {
      const first = ([...(c[key] || '').normalize('NFD')][0] || '#').toUpperCase();
      const l = /\p{L}/u.test(first) ? first : '#';
      const r = row(c, i++);
      if (!firstRow.has(l)) {
        firstRow.set(l, r);
        if (list.length > 12) { r.dataset.letter = l; r.classList.add('lettered'); }
      }
      add(body, r);
    }
    if (list.length > 12) jump = jumpStrip(firstRow);
  }
  return [head, bar, jump, body];
}

// --------------------------------------------------------------- routing

function renderMain({ keepScroll = false } = {}) {
  const scroll = mainEl.scrollTop;
  if (route.name !== 'list') return;
  if (!state.selected.size) anchor = -1;
  clear(mainEl);
  mainEl.className = 'main list-view';
  add(mainEl, renderList());
  if (keepScroll) mainEl.scrollTop = scroll;
}

async function onRoute() {
  const next = parseRoute();
  if (route.name === 'cal-edit' && calEditorIsDirty() && next.name !== 'cal-edit') {
    const leave = await confirmDialog('Discard changes?', 'This event has changes that are not saved.', 'Discard', { danger: true });
    if (!leave) {
      history.replaceState({ depth }, '', route.id ? `#/calendar/edit/${route.id}${route.at ? `/${route.at}` : ''}` : '#/calendar/new');
      return;
    }
  }
  if (route.name === 'edit' && editorIsDirty() && !(next.name === 'edit' && next.id === route.id)) {
    const leave = await confirmDialog('Discard changes?', 'This contact has changes that are not saved.', 'Discard', { danger: true });
    if (!leave) {
      history.replaceState({ depth }, '', route.id ? `#/c/${route.id}/edit` : '#/new');
      return;
    }
  }
  route = next;
  cursor = -1;
  anchor = -1;
  if (history.state?.depth === undefined) remember({ depth: depth + 1 });
  depth = history.state.depth;
  closePopover();
  document.body.classList.remove('nav-open');
  document.body.classList.toggle('app-calendar', inCalendar());
  if (route.name !== 'settings') lastApp = inCalendar() ? 'calendar' : 'contacts';
  renderSide();
  mainEl.className = 'main';
  if (route.name !== 'list') { state.selected.clear(); }
  switch (route.name) {
    case 'detail': await showDetail(mainEl, route.id); break;
    case 'edit': await showEditor(mainEl, route.id); break;
    case 'merge': await showMerge(mainEl); break;
    case 'trash': await showTrash(mainEl); break;
    case 'settings': await showSettings(mainEl, route.tab); break;
    case 'calendar': await showCalendar(mainEl, route); break;
    case 'cal-edit': await showEventEditor(mainEl, route); break;
    default: renderMain(); restoreListPlace();
  }
}

function shortcutsDialog() {
  const calendarKeys = [['t', 'Today'], ['j / k', 'Next / previous period'], ['d w m a', 'Day, week, month, schedule'], ['c', 'Create event']];
  if (route.name === 'calendar') {
    dialog({ title: 'Keyboard shortcuts', body: h('dl', { class: 'keys' }, calendarKeys.map(([k, d]) => [h('dt', {}, h('kbd', {}, k)), h('dd', {}, d)])), actions: [{ label: 'Close' }] });
    return;
  }
  const keys = [['/', 'Search'], ['c', 'Create contact'], ['j / k', 'Next / previous contact (also ← → on a contact\'s page)'], ['Enter', 'Open contact'],
    ['x', 'Select contact'], ['s', 'Star contact'], ['e', 'Edit contact'], ['#', 'Delete'], ['Esc', 'Back, or clear selection'], ['?', 'This list']];
  dialog({ title: 'Keyboard shortcuts', body: h('dl', { class: 'keys' }, keys.map(([k, d]) => [h('dt', {}, h('kbd', {}, k)), h('dd', {}, d)])), actions: [{ label: 'Close' }] });
}

function moveCursor(delta) {
  const rows = [...mainEl.querySelectorAll('.row[data-id]')];
  if (!rows.length) return;
  cursor = Math.max(0, Math.min(rows.length - 1, cursor + delta));
  rows[cursor].focus();
  rows[cursor].scrollIntoView({ block: 'nearest' });
}

// x toggles the row with the keyboard cursor; shift+x gives the rows from
// the last one toggled to this one its new state. `on` forces selecting.
function selectAtCursor(range, on = null) {
  const rows = [...mainEl.querySelectorAll('.row[data-id]')];
  if (cursor < 0 || cursor >= rows.length) return;
  const id = Number(rows[cursor].dataset.id);
  const select = on ?? !state.selected.has(id);
  const [lo, hi] = range && anchor >= 0 ? [Math.min(anchor, cursor), Math.max(anchor, cursor)] : [cursor, cursor];
  for (let i = lo; i <= hi && i < shown.length; i++) {
    if (select) state.selected.add(shown[i].id); else state.selected.delete(shown[i].id);
  }
  if (!range || anchor < 0) anchor = cursor;
  const at = cursor;
  renderMain({ keepScroll: true });
  cursor = at;
  if (state.selected.size && anchor < 0) anchor = at;
  moveCursor(0);
}

function onKey(ev) {
  const t = ev.target;
  const typing = t instanceof HTMLElement && (t.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(t.tagName));
  if (ev.ctrlKey || ev.metaKey || ev.altKey || document.querySelector('dialog[open]')) return;
  if (ev.key === 'Escape') {
    if (typing && t === searchEl) { searchEl.value = ''; state.query = ''; searchEl.blur(); renderMain(); return; }
    if (typing) return;
    if (state.selected.size) { state.selected.clear(); renderMain({ keepScroll: true }); } else if (!['list', 'edit', 'calendar', 'cal-edit'].includes(route.name)) back();
    return;
  }
  if (typing) return;
  if (route.name === 'calendar') { if (ev.key === '?') shortcutsDialog(); else calendarKey(ev); return; }
  const focused = document.activeElement && document.activeElement.closest ? document.activeElement.closest('.row[data-id]') : null;
  const id = focused ? Number(focused.dataset.id) : route.name === 'detail' ? route.id : null;
  switch (ev.key) {
    case '/': ev.preventDefault(); searchEl.focus(); searchEl.select(); break;
    case 'c': newContact(); break;
    case '?': shortcutsDialog(); break;
    case 'j': case 'ArrowRight':
      if (route.name === 'list' && ev.key === 'j') moveCursor(1); else if (route.name === 'detail') stepContact(1);
      break;
    case 'k': case 'ArrowLeft':
      if (route.name === 'list' && ev.key === 'k') moveCursor(-1); else if (route.name === 'detail') stepContact(-1);
      break;
    case 'x': case 'X':
      if (focused) { cursor = [...mainEl.querySelectorAll('.row[data-id]')].indexOf(focused); selectAtCursor(ev.shiftKey); }
      break;
    case 'J': case 'K': case 'ArrowDown': case 'ArrowUp':
      // Shift with a move extends the selection to the next row.
      if (route.name !== 'list' || !ev.shiftKey) break;
      ev.preventDefault();
      if (cursor < 0) { moveCursor(0); selectAtCursor(false, true); }
      if (anchor < 0) anchor = cursor;
      moveCursor(ev.key === 'J' || ev.key === 'ArrowDown' ? 1 : -1);
      selectAtCursor(true, true);
      break;
    case 's': if (id) { const c = state.contacts.find((x) => x.id === id); if (c) setStar([id], !c.starred); } break;
    case 'e': if (id) { if (focused) leaveList(cursor >= 0 ? cursor : [...mainEl.querySelectorAll('.row[data-id]')].indexOf(focused)); go(`#/c/${id}/edit`); } break;
    case '#': if (state.selected.size) removeContacts([...state.selected]); else if (id) removeContacts([id], () => { if (route.name === 'detail') back(); }); break;
    default:
  }
}

async function start() {
  try {
    await loadSession();
    applyAccent();
  } catch (e) {
    if (e.status === 401) return showLogin(root, start);
    add(clear(root), emptyState('x', 'Davit cannot start', e.message, button('Try again', () => location.reload(), { kind: 'primary' })));
    return;
  }
  initFilters();
  frame();
  startNotifier();
  onChange(() => { renderAccount(); renderSide(); renderMain({ keepScroll: true }); });
  window.addEventListener('hashchange', onRoute);
  document.addEventListener('keydown', onKey);
  window.addEventListener('davit:signed-out', () => location.reload());
  // Changes made on a phone appear without a manual refresh.
  const refresh = () => {
    if (document.hidden) return;
    if (route.name === 'calendar') refreshCalendar(); else loadContacts({ quiet: true });
  };
  setInterval(refresh, 45000);
  window.addEventListener('focus', refresh);
  // Opened at the bare address: start in the app chosen in Settings.
  if (['', '#', '#/'].includes(location.hash) && setting('startApp', 'contacts') === 'calendar') history.replaceState(null, '', calendarHome());
  await onRoute();
  await loadContacts();
}

start();
