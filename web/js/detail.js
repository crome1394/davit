// One contact, read-only: the page you land on from the list.

import { get, post } from './api.js';
import { h, add, clear, icon, iconButton, button, menu, showError, avatar, when, prettyDate, capital, dialog, download, toast, copyText } from './dom.js';
import { state, go, back, removeContacts, setStar, labelMenu, moveContacts, loadContacts, emptyState, setMe, setting, saveSettings } from './app.js';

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

// Every field the editor knows, in sections, so the page shows what is
// missing as well as what is there. `list` fields hold several entries.
const SECTIONS = [
  { title: 'Contact details', fields: [
    { key: 'emails', label: 'Email', icon: 'mail', list: true, show: (e) => h('a', { href: `mailto:${e.value}` }, e.value), copy: (e) => e.value },
    { key: 'phones', label: 'Phone', icon: 'phone', list: true, show: (p) => h('a', { href: `tel:${p.value.replace(/[^\d+*#,;]/g, '')}` }, p.value), copy: (p) => p.value },
    { key: 'addresses', label: 'Address', icon: 'pin', list: true, show: (a) => h('span', {}, address(a)), copy: addressText },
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

/** One row of the page: field name, value (or a dash), copy button. */
function fieldRow(f, label, value, note, copy) {
  const empty = value === null;
  return h('div', { class: 'frow' + (empty ? ' blank' : ''), 'data-field': f.key },
    h('div', { class: 'field-label' }, label ? [f.icon ? icon(f.icon) : h('span', { class: 'icon' }), h('span', {}, label)] : null),
    h('div', { class: 'field-value' }, empty ? h('span', { class: 'dash' }, '—') : value, note ? h('span', { class: 'detail-note' }, ` · ${note}`) : null),
    h('div', { class: 'field-acts' }, copy ? iconButton('copy', 'Copy', () => copyText(copy), 'hover-only') : null));
}

function sectionCard(sec, c, showEmpty) {
  const rows = [];
  for (const f of sec.fields) {
    if (f.list) {
      const items = c[f.key];
      items.forEach((item, i) => rows.push(fieldRow(f, i ? '' : f.label, f.show(item), f.note ? f.note(item) : typeLabel(item), f.copy && f.copy(item))));
      if (!items.length && showEmpty) rows.push(fieldRow(f, f.label, null));
    } else {
      const v = (c[f.key] || '').trim();
      if (v) rows.push(fieldRow(f, f.label, f.show ? f.show(c[f.key]) : c[f.key]));
      else if (showEmpty) rows.push(fieldRow(f, f.label, null));
    }
  }
  return rows.length ? h('section', { class: 'card fields' }, h('h2', {}, sec.title), rows) : null;
}

export async function showDetail(main, id) {
  add(clear(main), h('p', { class: 'loading' }, 'Loading…'));
  let data;
  try {
    data = await get(`/contacts/${id}`);
  } catch (e) {
    add(clear(main), emptyState('user', 'Contact not found', e.status === 404 ? 'It may have been deleted. Look in the trash.' : e.message,
      button('Back to contacts', () => go('#/'), { kind: 'primary' })));
    return;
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

  const head = h('div', { class: 'detail-head' },
    iconButton('back', 'Back', () => back()),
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

  const cards = SECTIONS.map((sec) => sectionCard(sec, c, showEmpty));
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
