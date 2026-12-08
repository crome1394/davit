// Shared state and the actions several views use.

import { get, post, put } from './api.js';
import { h, add, menu, toast, showError, promptDialog, confirmDialog, dialog, button, download, icon, setClock } from './dom.js';

export const state = {
  session: null,
  bookId: null,
  contacts: [],
  labels: [],
  trash: 0,
  rev: 0,
  loaded: false,
  selected: new Set(),
  query: '',
  order: [],         // contact ids in the order the list last showed them
  lastViewed: null,  // the contact whose page was shown last
};

const listeners = new Set();
export const onChange = (fn) => listeners.add(fn);
export const changed = () => listeners.forEach((fn) => fn());

export const bookPath = () => `/books/${state.bookId}`;
export const currentBook = () => state.session.books.find((b) => b.id === state.bookId);
export const setting = (key, fallback) => (state.session.settings[key] ?? fallback);

// The contact the signed-in person marked as themselves, with its current
// photo when it is in the list on screen.
export function meContact() {
  const me = state.session.user.me;
  if (!me) return null;
  return state.contacts.find((c) => c.id === me.id) || me;
}

export async function setMe(contactId) {
  try {
    await put('/account/me', { contactId });
    await loadSession();
    changed();
    toast(contactId ? 'Marked as your own contact. Your picture now comes from it.' : 'No longer marked as your own contact.');
  } catch (e) { showError(e); }
}

/** Goes to a page. `replace` swaps the current history entry, so Back
 * skips the page being left (the editor after saving, say). */
export function go(hash, { replace = false } = {}) {
  if (location.hash === hash) window.dispatchEvent(new HashChangeEvent('hashchange'));
  else if (replace) location.replace(hash);
  else location.hash = hash;
}

// Each history entry Davit shows records how many of its own pages lie
// behind it, so Back never leaves Davit and is never offered a loop.
export const canGoBack = () => (history.state?.depth ?? 0) > 0;

/** Back to the page before; `fallback` when Davit was opened here. */
export function back(fallback = '#/') {
  if (canGoBack()) history.back(); else go(fallback, { replace: true });
}

/** Adds to what the current history entry remembers. */
export function remember(patch) {
  history.replaceState({ ...history.state, ...patch }, '');
}

export async function loadSession() {
  state.session = await get('/session');
  const saved = Number(localStorage.getItem('davit.book'));
  const books = state.session.books;
  state.bookId = (books.find((b) => b.id === saved) || books[0]).id;
}

export function chooseBook(id) {
  state.bookId = id;
  localStorage.setItem('davit.book', String(id));
  state.selected.clear();
  state.loaded = false;
  return loadContacts();
}

export async function loadContacts({ quiet = false } = {}) {
  try {
    const data = await get(`${bookPath()}/contacts`);
    // A background refresh that finds nothing new leaves the page alone.
    if (quiet && state.loaded && data.rev === state.rev && data.trash === state.trash) return;
    state.contacts = data.contacts;
    state.labels = data.labels;
    state.trash = data.trash;
    state.rev = data.rev;
    state.loaded = true;
    const ids = new Set(data.contacts.map((c) => c.id));
    for (const id of [...state.selected]) if (!ids.has(id)) state.selected.delete(id);
    changed();
  } catch (e) {
    if (!quiet) showError(e);
  }
}

// The colour theme follows the account, so it is the same in every browser.
export function applyAccent() {
  setClock(setting('clock', 'auto'));
  const accent = setting('accent', 'teal');
  if (accent === 'teal') delete document.documentElement.dataset.accent;
  else document.documentElement.dataset.accent = accent;
}

export async function saveSettings(patch) {
  Object.assign(state.session.settings, patch);
  applyAccent();
  changed();
  try {
    await put('/account', { settings: state.session.settings });
  } catch (e) {
    showError(e);
  }
}

export function sorted(list) {
  const key = setting('sort', 'given') === 'family' ? 'sortFamily' : 'sortGiven';
  const collator = new Intl.Collator(undefined, { sensitivity: 'base', numeric: true });
  return [...list].sort((a, b) => collator.compare(a[key], b[key]) || a.id - b.id);
}

export function labelCount(name) {
  const n = name.toLowerCase();
  return state.contacts.filter((c) => c.labels.some((l) => l.toLowerCase() === n)).length;
}

export async function removeContacts(ids, after) {
  if (!ids.length) return;
  try {
    const res = await post(`${bookPath()}/delete`, { ids });
    ids.forEach((id) => state.selected.delete(id));
    await loadContacts();
    if (after) after();
    toast(ids.length === 1 ? 'Contact moved to trash.' : `${ids.length} contacts moved to trash.`, {
      action: {
        label: 'Undo',
        run: async () => {
          try {
            await post(`${bookPath()}/trash/restore`, { ids: res.trash });
            await loadContacts();
          } catch (e) { showError(e); }
        },
      },
    });
  } catch (e) {
    showError(e);
  }
}

export async function setStar(ids, starred) {
  // Shown at once; the server catches up and a reload confirms.
  for (const c of state.contacts) if (ids.includes(c.id)) c.starred = starred;
  changed();
  try {
    await post(`${bookPath()}/star`, { ids, starred });
  } catch (e) {
    showError(e);
  }
  await loadContacts();
}

export async function createLabel() {
  const name = await promptDialog('New label', 'Name', '', 'Create');
  if (!name || !name.trim()) return null;
  try {
    const res = await post(`${bookPath()}/labels`, { name });
    await loadContacts();
    return res.name;
  } catch (e) {
    showError(e);
    return null;
  }
}

/** The label picker for a set of contacts. For one contact, ticking
 * applies at once; several get labelsDialog. */
export function labelMenu(anchor, ids, done) {
  if (ids.length > 1) { labelsDialog(ids, done); return; }
  const chosen = state.contacts.filter((c) => ids.includes(c.id));
  const has = (label) => chosen.every((c) => c.labels.some((l) => l.toLowerCase() === label.toLowerCase()));
  const apply = async (body) => {
    try {
      await post(`${bookPath()}/labels/apply`, { ids, ...body });
      await loadContacts();
      if (done) done();
    } catch (e) { showError(e); }
  };
  menu(anchor, [
    { node: h('div', { class: 'menu-title' }, 'Labels') },
    ...state.labels.map((l) => ({
      label: l, icon: 'label', checked: has(l),
      run: () => apply(has(l) ? { remove: [l] } : { add: [l] }),
    })),
    state.labels.length ? '-' : null,
    { label: 'Create label…', icon: 'plus', run: async () => { const l = await createLabel(); if (l) apply({ add: [l] }); } },
  ]);
}

/** Labels for several contacts at once. Each label shows whether all,
 * some or none of them have it; clicking steps through those states
 * (some only where it started), and Apply adds and removes in one go. */
function labelsDialog(ids, done) {
  const chosen = state.contacts.filter((c) => ids.includes(c.id));
  const count = (l) => chosen.filter((c) => c.labels.some((x) => x.toLowerCase() === l.toLowerCase())).length;
  const list = h('div', { class: 'label-pick' });
  const rows = []; // { name, start, now }: 'all' | 'some' | 'none'
  const addRow = (name, start, now = start) => {
    const n = count(name);
    const r = { name, start, now, show: null };
    const box = h('input', { type: 'checkbox' });
    const show = () => {
      box.checked = r.now === 'all';
      box.indeterminate = r.now === 'some';
      note.textContent = r.now === 'some' ? `${n} of ${chosen.length}` : r.now === r.start ? '' : r.now === 'all' ? 'add to all' : 'remove from all';
      line.classList.toggle('changed', r.now !== r.start);
    };
    const cycle = ['all', 'none', ...(start === 'some' ? ['some'] : [])];
    box.addEventListener('click', (ev) => {
      ev.preventDefault();
      r.now = cycle[(cycle.indexOf(r.now) + 1) % cycle.length];
      // preventDefault on a checkbox click restores its old look after the
      // handler, so the new state is drawn once that has happened.
      setTimeout(show);
    });
    const note = h('span', { class: 'label-note' });
    const line = h('label', { class: 'label-pick-row' }, box, icon('label'), h('span', { class: 'grow' }, name), note);
    add(list, line);
    r.show = show;
    rows.push(r);
    show();
  };
  for (const l of state.labels) {
    const n = count(l);
    addRow(l, n === chosen.length ? 'all' : n ? 'some' : 'none');
  }
  const field = h('input', { class: 'input', placeholder: 'New label', 'aria-label': 'New label' });
  const addNew = (ev) => {
    ev.preventDefault();
    const v = field.value.trim();
    if (!v) return;
    const known = rows.find((r) => r.name.toLowerCase() === v.toLowerCase());
    if (known) { known.now = 'all'; known.show(); } else addRow(v, 'none', 'all');
    field.value = '';
  };
  dialog({
    title: `Labels for ${chosen.length} contacts`,
    body: [
      h('p', { class: 'hint' }, 'A dash means some of them have the label. Click to give it to all of them, take it from all of them, or leave it as it was.'),
      list,
      h('form', { class: 'menu-form', onsubmit: addNew }, field, button('Add', null, { type: 'submit', kind: 'text' })),
    ],
    actions: [{ label: 'Cancel' }, {
      label: 'Apply', kind: 'primary',
      run: async () => {
        const addL = rows.filter((r) => r.now === 'all' && r.start !== 'all').map((r) => r.name);
        const remove = rows.filter((r) => r.now === 'none' && r.start !== 'none').map((r) => r.name);
        if (!addL.length && !remove.length) return true;
        await post(`${bookPath()}/labels/apply`, { ids, add: addL, remove });
        await loadContacts();
        const parts = [addL.length ? `Added ${addL.join(', ')}` : '', remove.length ? `${addL.length ? 'removed' : 'Removed'} ${remove.join(', ')}` : ''].filter(Boolean);
        toast(`${parts.join(' and ')} for ${chosen.length} contacts.`);
        if (done) done();
        return true;
      },
    }],
  });
}

export function exportContacts(ids) {
  download(`/api${bookPath()}/export${ids && ids.length ? `?ids=${ids.join(',')}` : ''}`);
}

export async function moveContacts(anchor, ids, done) {
  const others = state.session.books.filter((b) => b.id !== state.bookId);
  menu(anchor, [
    { node: h('div', { class: 'menu-title' }, 'Move to') },
    ...others.map((b) => ({
      label: b.name, icon: 'book',
      run: async () => {
        try {
          const res = await post(`${bookPath()}/move`, { ids, to: b.id });
          toast(`Moved ${res.moved} to ${b.name}.` + (res.skipped ? ` ${res.skipped} already there.` : ''));
          ids.forEach((id) => state.selected.delete(id));
          await loadContacts();
          if (done) done();
        } catch (e) { showError(e); }
      },
    })),
  ]);
}

export async function mergeContacts(ids, after) {
  const names = state.contacts.filter((c) => ids.includes(c.id)).map((c) => c.name);
  const ok = await confirmDialog('Merge contacts', `Merge ${names.join(', ')} into one contact? Every detail is kept; the extra copies go to the trash.`, 'Merge');
  if (!ok) return;
  try {
    const res = await post(`${bookPath()}/merge`, { ids });
    state.selected.clear();
    await loadContacts();
    toast('Contacts merged.');
    if (after) after(res.id);
  } catch (e) {
    showError(e);
  }
}

export function emptyState(iconName, title, text, action) {
  return h('div', { class: 'empty' }, icon(iconName, 'big'), h('h2', {}, title), h('p', {}, text), action || null);
}
