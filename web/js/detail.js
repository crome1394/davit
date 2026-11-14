// One contact, read-only: the page you land on from the list.

import { get, post } from './api.js';
import { h, add, clear, icon, iconButton, button, menu, showError, avatar, when, prettyDate, capital, dialog, download, toast, copyText } from './dom.js';
import { state, go, removeContacts, setStar, labelMenu, moveContacts, loadContacts, emptyState, setMe } from './app.js';

export function typeLabel(item) {
  if (item.type === 'custom') return item.label;
  return capital(item.type || '');
}

const CHAT = { xmpp: 'XMPP', matrix: 'Matrix', sip: 'SIP', skype: 'Skype', telegram: 'Telegram', whatsapp: 'WhatsApp', signal: 'Signal', irc: 'IRC', 'x-other': '' };

function line(iconName, content, note, copy) {
  return h('div', { class: 'detail-line' }, iconName ? icon(iconName) : h('span', { class: 'icon' }),
    h('div', { class: 'detail-text' }, content, note ? h('span', { class: 'detail-note' }, ` · ${note}`) : null),
    copy ? iconButton('copy', 'Copy', () => copyText(copy), 'hover-only') : null);
}

/** Only web addresses become links; anything else stays plain text. */
function webLink(value) {
  const href = /^https?:\/\//i.test(value) ? value : /^[\w-]+(\.[\w-]+)+(\/\S*)?$/.test(value) ? `https://${value}` : null;
  return href ? h('a', { href, target: '_blank', rel: 'noopener noreferrer' }, value) : value;
}

function address(a) {
  const lines = [a.street, a.ext, a.pobox, [a.city, a.region, a.postcode].filter(Boolean).join(', '), a.country].filter(Boolean);
  return lines.flatMap((l, i) => (i ? [h('br', {}), l] : [l]));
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

  const more = (ev) => {
    const b = ev.currentTarget;
    menu(b, [
      { label: 'Export', icon: 'download', run: () => download(`/api/contacts/${id}/vcard`) },
      { label: 'Show QR code', icon: 'qr', run: () => qrDialog(id, name) },
      { label: 'History', icon: 'clock', run: () => historyDialog(id, reload) },
      state.session.books.length > 1 ? { label: 'Move to…', icon: 'move', run: () => moveContacts(b, [id], () => go('#/')) } : null,
      isMe ? { label: 'This is not me', icon: 'user', run: async () => { await setMe(null); reload(); } }
        : { label: 'This is me', icon: 'user', run: async () => { await setMe(id); reload(); } },
      '-',
      { label: 'Delete', icon: 'trash', danger: true, run: () => removeContacts([id], () => go('#/')) },
    ]);
  };

  const head = h('div', { class: 'detail-head' },
    iconButton('back', 'Back', () => (history.length > 1 ? history.back() : go('#/'))),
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

  const card = h('section', { class: 'card' }, h('h2', {}, 'Contact details'));
  const lines = [];
  c.emails.forEach((e, i) => lines.push(line(i ? null : 'mail', h('a', { href: `mailto:${e.value}` }, e.value), typeLabel(e), e.value)));
  c.phones.forEach((p, i) => lines.push(line(i ? null : 'phone', h('a', { href: `tel:${p.value.replace(/[^\d+*#,;]/g, '')}` }, p.value), typeLabel(p), p.value)));
  c.addresses.forEach((a, i) => {
    const text = [a.street, a.city, a.region, a.postcode, a.country].filter(Boolean).join(', ');
    lines.push(line(i ? null : 'pin', h('span', {}, address(a)), typeLabel(a), text));
  });
  c.dates.forEach((d, i) => lines.push(line(i ? null : 'calendar', prettyDate(d.value), typeLabel(d))));
  c.urls.forEach((u, i) => lines.push(line(i ? null : 'link', webLink(u.value), typeLabel(u), u.value)));
  c.ims.forEach((m, i) => lines.push(line(i ? null : 'chat', m.value, CHAT[m.type] ?? capital(m.type), m.value)));
  c.related.forEach((r, i) => lines.push(line(i ? null : 'heart', r.value, typeLabel(r))));
  c.custom.forEach((f, i) => lines.push(line(i ? null : 'tool', f.value, f.label)));
  if (c.notes) lines.push(line('note', h('span', { class: 'notes' }, c.notes)));
  if (!lines.length) lines.push(h('p', { class: 'hint' }, 'No details yet. Choose Edit to add some.'));
  add(card, lines);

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
  add(clear(main), head, hero, card, foot);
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
