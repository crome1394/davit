// One contact, read-only: the page you land on from the list.

import { get, post, put } from './api.js';
import { TYPES, input, typePicker, dateInput, addressInputs } from './edit.js';
import { h, add, clear, icon, iconButton, button, menu, showError, avatar, when, prettyDate, capital, dialog, download, toast, copyText } from './dom.js';
import { state, go, back, removeContacts, setStar, labelMenu, moveContacts, loadContacts, emptyState, setMe, setting, saveSettings, sorted } from './app.js';

export function typeLabel(item) {
  if (item.type === 'custom') return item.label;
  return capital(item.type || '');
}

const CHAT = { xmpp: 'XMPP', matrix: 'Matrix', sip: 'SIP', skype: 'Skype', telegram: 'Telegram', whatsapp: 'WhatsApp', signal: 'Signal', irc: 'IRC', 'x-other': '' };

/** Only web addresses become links; anything else stays plain text. */
function webLink(value) {
  const href = /^https?:\/\//i.test(value) ? value : /^[\w-]+(\.[\w-]+)+(\/\S*)?$/.test(value) ? `https://${value}` : null;
  return href ? h('a', { href, target: '_blank', rel: 'noopener noreferrer' }, value) : value;
}

function address(a) {
  const lines = [a.street, a.ext, a.pobox, [a.city, a.region, a.postcode].filter(Boolean).join(', '), a.country].filter(Boolean);
  return lines.flatMap((l, i) => (i ? [h('br', {}), l] : [l]));
}

const addressText = (a) => [a.street, a.city, a.region, a.postcode, a.country].filter(Boolean).join(', ');

// Opens the address in Google Maps, in a new tab. Nothing is sent to
// Google until the button is clicked. Its clicks are its own, not the
// row's (which would delay the link or start editing).
function mapButton(a) {
  const q = addressText(a) || a.pobox;
  if (!q) return null;
  const own = (ev) => ev.stopPropagation();
  return h('a', {
    class: 'icon-btn map-link', href: `https://www.google.com/maps/search/?api=1&query=${encodeURIComponent(q)}`,
    target: '_blank', rel: 'noopener noreferrer', title: 'Open in Google Maps', 'aria-label': 'Open in Google Maps', onclick: own, ondblclick: own,
  }, icon('map'));
}

// Every field the editor knows, in sections, so the page shows what is
// missing as well as what is there. `list` fields hold several entries.
const SECTIONS = [
  { title: 'Contact details', fields: [
    { key: 'emails', label: 'Email', icon: 'mail', list: true, show: (e) => h('a', { href: `mailto:${e.value}` }, e.value), copy: (e) => e.value },
    { key: 'phones', label: 'Phone', icon: 'phone', list: true, show: (p) => h('a', { href: `tel:${p.value.replace(/[^\d+*#,;]/g, '')}` }, p.value), copy: (p) => p.value },
    { key: 'addresses', label: 'Address', icon: 'pin', list: true, show: (a) => h('span', {}, address(a)), after: mapButton, copy: addressText },
    { key: 'urls', label: 'Website', icon: 'link', list: true, show: (u) => webLink(u.value), copy: (u) => u.value },
    { key: 'ims', label: 'Chat', icon: 'chat', list: true, show: (m) => m.value, note: (m) => CHAT[m.type] ?? capital(m.type), copy: (m) => m.value },
  ] },
  { title: 'Name', fields: [
    { key: 'fullName', label: 'Display name', icon: 'user' },
    { key: 'prefix', label: 'Prefix' },
    { key: 'given', label: 'First name' },
    { key: 'middle', label: 'Middle name' },
    { key: 'family', label: 'Last name' },
    { key: 'suffix', label: 'Suffix' },
    { key: 'nickname', label: 'Nickname' },
    { key: 'phoneticGiven', label: 'Phonetic first name' },
    { key: 'phoneticFamily', label: 'Phonetic last name' },
  ] },
  { title: 'Work', fields: [
    { key: 'company', label: 'Company', icon: 'building' },
    { key: 'department', label: 'Department' },
    { key: 'title', label: 'Job title' },
  ] },
  { title: 'Personal', fields: [
    { key: 'dates', label: 'Birthday and dates', icon: 'calendar', list: true, show: (d) => prettyDate(d.value) },
    { key: 'related', label: 'Related people', icon: 'heart', list: true, show: (r) => r.value },
  ] },
  { title: 'More', fields: [
    { key: 'custom', label: 'Custom fields', icon: 'tool', list: true, show: (f) => f.value, note: (f) => f.label },
    { key: 'notes', label: 'Notes', icon: 'note', show: (n) => h('span', { class: 'notes' }, n) },
  ] },
];

// ------------------------------------------------------ editing in place
//
// Double-clicking a value (or its pencil) turns that one field into the
// editor's inputs. Enter or leaving the field saves the whole contact
// through the same PUT the editor uses, with the ETag it was loaded with,
// so the server changes only that field and never overwrites a newer
// version; Escape puts it back.

const BLANKS = {
  emails: () => ({ type: '', label: '', value: '' }),
  phones: () => ({ type: 'mobile', label: '', value: '' }),
  addresses: () => ({ type: 'home', label: '', street: '', ext: '', pobox: '', city: '', region: '', postcode: '', country: '' }),
  urls: () => ({ type: '', label: '', value: '' }),
  ims: () => ({ type: 'xmpp', label: '', value: '' }),
  dates: (m) => ({ type: m.dates.some((d) => d.type === 'birthday') ? 'anniversary' : 'birthday', label: '', value: '' }),
  related: () => ({ type: 'spouse', label: '', value: '' }),
  custom: () => ({ type: '', label: '', value: '' }),
};

/** The inputs for one field of `model`; `item` for an entry of a list. */
function inputsFor(f, model, item) {
  switch (f.key) {
    case 'emails': return [typePicker(item, TYPES.emails), input(item, 'value', 'Email', { type: 'email', inputMode: 'email' })];
    case 'phones': return [typePicker(item, TYPES.phones), input(item, 'value', 'Phone', { type: 'tel', inputMode: 'tel' })];
    case 'urls': return [typePicker(item, TYPES.urls), input(item, 'value', 'Website', { inputMode: 'url' })];
    case 'related': return [typePicker(item, TYPES.related), input(item, 'value', 'Name')];
    case 'ims': return [typePicker(item, TYPES.ims, false), input(item, 'value', 'Address or user name')];
    case 'addresses': return [typePicker(item, TYPES.addresses), addressInputs(item)];
    case 'dates': return [typePicker(item, TYPES.dates), dateInput(item)];
    case 'custom': return [input(item, 'label', 'Field name'), input(item, 'value', 'Value')];
    case 'notes': {
      const t = h('textarea', { class: 'input', rows: 4, placeholder: 'Notes', 'aria-label': 'Notes', value: model.notes, oninput: () => { model.notes = t.value; } });
      return [t];
    }
    default: return [input(model, f.key, f.label)];
  }
}

const isEmptyItem = (key, item) => (key === 'addresses'
  ? !['street', 'ext', 'pobox', 'city', 'region', 'postcode', 'country'].some((k) => (item[k] || '').trim())
  : !(item.value || '').trim());

/** One row of the page: field name, value (or a dash), its buttons. */
function fieldRow(f, label, value, note, { copy = null, edit = null, more = null, after = null } = {}) {
  const empty = value === null;
  const shown = h('div', { class: 'field-value' }, empty ? h('span', { class: 'dash' }, '—') : value, note ? h('span', { class: 'detail-note' }, ` · ${note}`) : null, after);
  if (edit) {
    // A link still opens on a single click, a moment later, so that a
    // double-click can edit it instead.
    let timer = 0;
    // Clicks inside the open field are the inputs' own (selecting text).
    const inEditor = (ev) => !!ev.target.closest('.inline-edit');
    shown.addEventListener('click', (ev) => {
      if (inEditor(ev)) return;
      const a = ev.target.closest('a');
      if (!a || ev.ctrlKey || ev.metaKey || ev.shiftKey || ev.button !== 0) return;
      ev.preventDefault();
      clearTimeout(timer);
      if (ev.detail > 1) return;
      timer = setTimeout(() => { if (a.target === '_blank') window.open(a.href, '_blank', 'noopener'); else location.href = a.href; }, 300);
    });
    shown.addEventListener('dblclick', (ev) => {
      if (inEditor(ev)) return;
      clearTimeout(timer);
      ev.preventDefault();
      getSelection()?.removeAllRanges();
      edit(row);
    });
    shown.title = empty ? `Double-click to add ${f.label.toLowerCase()}` : 'Double-click to edit';
  }
  const row = h('div', { class: 'frow' + (empty ? ' blank' : '') + (edit ? ' editable' : ''), 'data-field': f.key },
    h('div', { class: 'field-label' }, label ? [f.icon ? icon(f.icon) : h('span', { class: 'icon' }), h('span', {}, label)] : null),
    shown,
    h('div', { class: 'field-acts' },
      copy ? iconButton('copy', 'Copy', () => copyText(copy), 'hover-only') : null,
      edit ? iconButton(empty ? 'plus' : 'edit', `${empty ? 'Add' : 'Edit'} ${f.label.toLowerCase()}`, () => edit(row), 'hover-only') : null,
      more ? iconButton('plus', `Add another ${f.label.toLowerCase()}`, () => more(row), 'hover-only') : null));
  return row;
}

function sectionCard(sec, c, showEmpty, startEdit) {
  const rows = [];
  for (const f of sec.fields) {
    if (f.list) {
      const items = c[f.key];
      items.forEach((item, i) => rows.push(fieldRow(f, i ? '' : f.label, f.show(item), f.note ? f.note(item) : typeLabel(item), {
        copy: f.copy && f.copy(item),
        after: f.after ? f.after(item) : null,
        edit: (row) => startEdit(row, f, i),
        more: i === items.length - 1 ? (row) => startEdit(row, f, null, true) : null,
      })));
      if (!items.length && showEmpty) rows.push(fieldRow(f, f.label, null, null, { edit: (row) => startEdit(row, f, null) }));
    } else {
      const v = (c[f.key] || '').trim();
      const edit = (row) => startEdit(row, f, null);
      if (v) rows.push(fieldRow(f, f.label, f.show ? f.show(c[f.key]) : c[f.key], null, { edit }));
      else if (showEmpty) rows.push(fieldRow(f, f.label, null, null, { edit }));
    }
  }
  return rows.length ? h('section', { class: 'card fields' }, h('h2', {}, sec.title), rows) : null;
}

let renderToken = 0; // the latest contact page asked for; older loads give way

// Previous and next go through the contacts in the order the list showed
// them (or the whole address book, sorted, when no list was shown). The
// history entry is replaced, so Back still returns to the list.
function neighbours(id) {
  let order = state.order.length ? state.order : sorted(state.contacts).map((c) => c.id);
  if (!order.includes(id)) order = sorted(state.contacts).map((c) => c.id);
  const i = order.indexOf(id);
  return { i, n: order.length, prev: i > 0 ? order[i - 1] : null, next: i >= 0 && i < order.length - 1 ? order[i + 1] : null };
}

export function stepContact(delta) {
  const id = Number(location.hash.split('/')[2]);
  const nb = neighbours(id);
  const to = delta < 0 ? nb.prev : nb.next;
  if (to) go(`#/c/${to}`, { replace: true });
}

export async function showDetail(main, id) {
  const token = ++renderToken;
  add(clear(main), h('p', { class: 'loading' }, 'Loading…'));
  let data;
  try {
    data = await get(`/contacts/${id}`);
  } catch (e) {
    if (token !== renderToken) return;
    add(clear(main), emptyState('user', 'Contact not found', e.status === 404 ? 'It may have been deleted. Look in the trash.' : e.message,
      button('Back to contacts', () => go('#/'), { kind: 'primary' })));
    return;
  }
  if (token !== renderToken) return;
  renderDetail(main, id, data);
}

function renderDetail(main, id, data) {
  const here = () => location.hash === `#/c/${id}`;
  let editing = null; // the open field: { row, done }
  let busy = false;

  // Opens one field for editing. `index` is the entry of a list field, or
  // null to add one; `below` adds it as a new row under `row`.
  function startEdit(row, f, index, below = false) {
    if (busy) return;
    if (editing) { editing.done(true); return; }
    const model = structuredClone(data.contact);
    delete model.other;
    delete model.hasPhoto;
    const before = JSON.stringify(model);
    let item = null;
    if (f.list) {
      if (index === null) { item = BLANKS[f.key](model); model[f.key].push(item); } else item = model[f.key][index];
    }
    const box = h('div', { class: 'inline-edit' + (f.key === 'addresses' || f.key === 'dates' ? ' tall' : '') }, inputsFor(f, model, item),
      h('span', { class: 'hint inline-hint' }, f.key === 'notes' ? 'Ctrl+Enter to save · Esc to cancel' : 'Enter to save · Esc to cancel'));
    const target = below ? fieldRow(f, '', null) : row;
    if (below) row.after(target);
    const value = target.querySelector('.field-value');
    const kept = [...value.childNodes];
    value.replaceChildren(box);
    target.classList.add('editing');

    const close = () => {
      if (below) target.remove();
      else { value.replaceChildren(...kept); target.classList.remove('editing'); }
      editing = null;
    };
    const done = async (save) => {
      if (busy) return;
      if (!save) { close(); return; }
      if (f.list && isEmptyItem(f.key, item)) model[f.key].splice(model[f.key].indexOf(item), 1);
      if (JSON.stringify(model) === before) { close(); return; }
      if (f.key === 'custom' && item && item.value.trim() && !item.label.trim()) { showError(new Error('Give the custom field a name.')); return; }
      const bad = box.querySelector('input[type=email]:invalid');
      if (bad) { bad.focus(); showError(new Error('That email address does not look right.')); return; }
      busy = true;
      target.classList.add('saving');
      try {
        const res = await put(`/contacts/${id}`, { etag: data.etag, contact: model });
        editing = null;
        loadContacts({ quiet: true });
        toast('Saved.', { ms: 2000 });
        if (here()) {
          const scroll = main.scrollTop;
          renderDetail(main, id, res);
          main.scrollTop = scroll;
        }
      } catch (e) {
        busy = false;
        target.classList.remove('saving');
        if (e.data && e.data.conflict) {
          close();
          dialog({
            title: 'This contact changed elsewhere',
            body: h('p', {}, 'A phone or another browser changed this contact after this page was loaded, so saving would undo that change. The page now shows the current version; your change here is not saved.'),
            actions: [{ label: 'OK', kind: 'primary' }],
          });
          if (here()) showDetail(main, id);
        } else {
          // The field stays open so the change can be corrected.
          if (f.list && !model[f.key].includes(item)) model[f.key].push(item);
          showError(e);
        }
      }
    };
    editing = { row: target, done };
    box.addEventListener('keydown', (ev) => {
      if (ev.key === 'Escape') { ev.preventDefault(); ev.stopPropagation(); done(false); }
      else if (ev.key === 'Enter' && (ev.target.tagName !== 'TEXTAREA' || ev.ctrlKey || ev.metaKey)) { ev.preventDefault(); done(true); }
    });
    // Leaving the field saves it; moving between its own inputs does not.
    box.addEventListener('focusout', () => setTimeout(() => {
      if (editing && editing.row === target && !box.contains(document.activeElement) && document.contains(box) && !document.querySelector('dialog[open]')) done(true);
    }, 0));
    const fields = [...box.querySelectorAll('input:not([hidden]), textarea, select')];
    const first = f.key === 'addresses' || f.key === 'dates' || f.key === 'custom' || !f.list ? fields.find((x) => x.tagName !== 'SELECT') : fields[fields.length - 1];
    (first || fields[0])?.focus();
  }

  const c = data.contact;
  const summary = state.contacts.find((x) => x.id === id) || { id, name: c.fullName, etag: data.etag, hasPhoto: c.hasPhoto, starred: c.starred };
  const name = c.fullName || summary.name || '(No name)';
  document.title = `${name} · Davit`;
  const reload = () => showDetail(main, id);
  const isMe = state.session.user.me && state.session.user.me.id === id;
  const job = [c.title, c.department, c.company].filter(Boolean).join(' · ');
  const showEmpty = setting('detailEmpty', 'show') === 'show';

  const more = (ev) => {
    const b = ev.currentTarget;
    menu(b, [
      { label: showEmpty ? 'Hide empty fields' : 'Show empty fields', icon: 'eye', run: async () => { await saveSettings({ detailEmpty: showEmpty ? 'hide' : 'show' }); reload(); } },
      '-',
      { label: 'Export', icon: 'download', run: () => download(`/api/contacts/${id}/vcard`) },
      { label: 'Show QR code', icon: 'qr', run: () => qrDialog(id, name) },
      { label: 'History', icon: 'clock', run: () => historyDialog(id, reload) },
      state.session.books.length > 1 ? { label: 'Move to…', icon: 'move', run: () => moveContacts(b, [id], () => back()) } : null,
      isMe ? { label: 'This is not me', icon: 'user', run: async () => { await setMe(null); reload(); } }
        : { label: 'This is me', icon: 'user', run: async () => { await setMe(id); reload(); } },
      '-',
      { label: 'Delete', icon: 'trash', danger: true, run: () => removeContacts([id], () => back()) },
    ]);
  };

  state.lastViewed = id;
  const nb = neighbours(id);
  const step = (dir) => {
    const b = iconButton(dir < 0 ? 'left' : 'right', dir < 0 ? 'Previous contact' : 'Next contact', () => stepContact(dir), 'step');
    b.disabled = !(dir < 0 ? nb.prev : nb.next);
    return b;
  };
  const head = h('div', { class: 'detail-head' },
    iconButton('back', 'Back', () => back()),
    nb.i >= 0 ? h('div', { class: 'stepper', role: 'group', 'aria-label': 'Other contacts' },
      step(-1), h('span', { class: 'step-count' }, `${nb.i + 1} of ${nb.n}`), step(1)) : null,
    h('span', { class: 'grow' }),
    iconButton('star', c.starred ? 'Remove star' : 'Star', async () => { await setStar([id], !c.starred); reload(); }, c.starred ? 'starred' : 'unstarred'),
    button('Edit', () => go(`#/c/${id}/edit`), { kind: 'primary', icon: 'edit' }),
    iconButton('more', 'More', more));

  const hero = h('div', { class: 'hero' },
    avatar({ id, name, etag: data.etag, hasPhoto: c.hasPhoto }, 'huge'),
    h('div', {},
      h('h1', {}, name, isMe ? h('span', { class: 'chip you', title: 'Marked as your own contact' }, 'You') : null),
      c.nickname ? h('p', { class: 'sub' }, `"${c.nickname}"`) : null,
      (c.phoneticGiven || c.phoneticFamily) ? h('p', { class: 'sub' }, [c.phoneticGiven, c.phoneticFamily].filter(Boolean).join(' ')) : null,
      job ? h('p', { class: 'sub' }, job) : null,
      h('div', { class: 'chips' },
        c.labels.map((l) => h('a', { class: 'chip', href: `#/label/${encodeURIComponent(l)}` }, l)),
        h('button', { class: 'chip add', type: 'button', onclick: (ev) => labelMenu(ev.currentTarget, [id], reload) }, icon('label'), c.labels.length ? 'Edit labels' : 'Add label'))));

  const cards = SECTIONS.map((sec) => sectionCard(sec, c, showEmpty, startEdit));
  if (!cards.some(Boolean)) cards.push(h('section', { class: 'card' }, h('p', { class: 'hint' }, 'No details yet. Choose Edit to add some, or show empty fields from the ⋮ menu.')));

  const foot = h('p', { class: 'detail-foot' }, `Last changed ${when(data.modified)}`);
  if (c.other.length) {
    add(foot, ' · ', h('button', {
      class: 'linkish', type: 'button',
      onclick: () => dialog({
        title: 'Other stored fields',
        body: [h('p', { class: 'hint' }, 'A phone or another app wrote these. Davit has no editor for them, keeps them exactly as they are, and syncs them back unchanged.'),
          h('dl', { class: 'other' }, c.other.map(([k, v]) => [h('dt', {}, k), h('dd', {}, v)]))],
        actions: [{ label: 'Close' }],
      }),
    }, `${c.other.length} other stored field${c.other.length === 1 ? '' : 's'}`));
  }

  main.className = 'main page';
  add(clear(main), head, hero, cards, foot);
}

function qrDialog(id, name) {
  dialog({
    title: 'Share by QR code',
    body: [h('img', { class: 'qr', src: `/api/contacts/${id}/qr`, alt: `QR code for ${name}` }),
      h('p', { class: 'hint' }, 'Scan with a phone camera to add this contact there. The code holds the name, company, phone numbers and email addresses.')],
    actions: [{ label: 'Close' }],
  });
}

async function historyDialog(id, reload) {
  let versions;
  try {
    versions = (await get(`/contacts/${id}/history`)).versions;
  } catch (e) { return showError(e); }
  const preview = h('div', { class: 'history-preview' }, h('p', { class: 'hint' }, 'Choose a version to see it.'));
  let chosen = null;
  const list = h('div', { class: 'history-list' }, versions.map((v) => h('button', {
    type: 'button', class: 'history-item',
    onclick: async (ev) => {
      list.querySelectorAll('.history-item').forEach((b) => b.classList.remove('active'));
      ev.currentTarget.classList.add('active');
      try {
        const d = await get(`/history/${v.id}`);
        chosen = v.id;
        const k = d.contact;
        const rows = [['Name', k.fullName], ['Company', [k.title, k.company].filter(Boolean).join(', ')],
          ['Email', k.emails.map((e) => e.value).join(', ')], ['Phone', k.phones.map((p) => p.value).join(', ')],
          ['Address', k.addresses.map((a) => [a.street, a.city, a.country].filter(Boolean).join(', ')).join(' / ')],
          ['Dates', k.dates.map((x) => prettyDate(x.value)).join(', ')], ['Labels', k.labels.join(', ')], ['Notes', k.notes]];
        add(clear(preview), h('dl', { class: 'other' }, rows.filter(([, val]) => val).map(([key, val]) => [h('dt', {}, key), h('dd', {}, val)])));
      } catch (e) { showError(e); }
    },
  }, h('strong', {}, when(v.saved)), h('span', {}, v.source ? `replaced by a change from ${v.source}` : ''))));
  dialog({
    title: 'History',
    wide: true,
    body: versions.length
      ? [h('p', { class: 'hint' }, 'Each entry is the contact as it was before a change. Restoring one makes it the current version; the present one joins this list.'),
        h('div', { class: 'history' }, list, preview)]
      : h('p', { class: 'hint' }, 'This contact has not been changed since it was created.'),
    actions: versions.length ? [{ label: 'Close' }, {
      label: 'Restore this version', kind: 'primary',
      run: async () => {
        if (!chosen) { toast('Choose a version first.'); return false; }
        await post(`/history/${chosen}/restore`);
        await loadContacts();
        reload();
        toast('Version restored.');
        return true;
      },
    }] : [{ label: 'Close' }],
  });
}
