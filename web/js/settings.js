// Settings: account, phone sync, security, backups, address books.

import { api, get, post, put, del } from './api.js';
import { h, add, clear, button, iconButton, icon, showError, when, avatar, dialog, toast, confirmDialog, promptDialog, copyText, download, timeField } from './dom.js';
import { state, go, loadSession, loadContacts, changed, saveSettings, setting, meContact, setMe, sorted } from './app.js';
import { cal, loadCalendars, subscribeDialog, subSettings, refreshSub, unsubscribe, TZ } from './calendar.js';
import { notifyPrefs, notifyState, askPermission, show, chime } from './notify.js';

// Settings come in groups: what both apps share, then each app's own, then
// what only the administrator sees. More are added as features arrive, so
// they are a list down the side, not a row of tabs.
export const GROUPS = [
  ['General', [['account', 'Account', 'user'], ['appearance', 'Appearance', 'sun'], ['security', 'Security', 'shield'], ['sync', 'Phone sync', 'sync'], ['dashboards', 'Dashboards', 'key']]],
  ['Contacts', [['contacts', 'Contacts', 'users'], ['books', 'Address books', 'book']]],
  ['Calendar', [['calendar', 'Calendar', 'calendar'], ['notifications', 'Notifications', 'bell'], ['invitations', 'Invitations', 'mail'], ['subscriptions', 'Subscriptions', 'link'], ['feeds', 'Feeds', 'upload']]],
  ['Administration', [['people', 'Accounts', 'users'], ['backups', 'Backups', 'archive'], ['server', 'Server', 'tool']], true],
];
// The tabs that belong to one app; the rest are shared.
export const appOfTab = (tab) => (GROUPS.find(([, tabs]) => tabs.some(([id]) => id === tab)) || ['General'])[0];

function field(label, control, hint) {
  return h('label', { class: 'field' }, h('span', {}, label), control, hint ? h('span', { class: 'hint' }, hint) : null);
}

function card(title, ...kids) {
  return h('section', { class: 'card' }, h('h2', {}, title), kids);
}

function table(headers, rows, empty) {
  if (!rows.length) return h('p', { class: 'hint' }, empty);
  return h('div', { class: 'table-wrap' }, h('table', { class: 'table' },
    h('thead', {}, h('tr', {}, headers.map((x) => h('th', {}, x)))),
    h('tbody', {}, rows.map((r) => h('tr', {}, r.map((cell) => h('td', {}, cell)))))));
}

export async function showSettings(main, tab) {
  document.title = 'Settings · Davit';
  main.className = 'main page settings-page';
  const groups = GROUPS.filter(([, , adminOnly]) => !adminOnly || state.session.user.admin);
  const all = groups.flatMap(([, tabs]) => tabs);
  if (!all.some(([id]) => id === tab)) tab = 'account';
  const label = all.find(([id]) => id === tab)[1];
  document.title = `${label} · Settings · Davit`;
  const nav = h('nav', { class: 'settings-nav', 'aria-label': 'Settings' }, groups.map(([name, tabs]) => [
    h('div', { class: 'settings-group' }, name),
    tabs.map(([id, text, ic]) => h('a', { class: `settings-link${id === tab ? ' active' : ''}`, href: `#/settings/${id}`, 'aria-current': id === tab ? 'page' : null }, icon(ic), h('span', {}, text))),
  ]));
  const body = h('div', { class: 'settings-body' }, h('p', { class: 'loading' }, 'Loading…'));
  add(clear(main), h('div', { class: 'list-head' }, h('h1', {}, 'Settings')), h('div', { class: 'settings-wrap' }, nav, h('div', { class: 'settings-main' }, h('h2', { class: 'settings-title' }, label), body)));
  const redraw = () => showSettings(main, tab);
  try {
    const parts = await PAGES[tab](redraw);
    add(clear(body), parts);
  } catch (e) {
    add(clear(body), h('p', { class: 'form-error' }, e.message));
  }
}

// -------------------------------------------------------------- account

async function account(redraw) {
  const u = state.session.user;
  const me = meContact();
  const name = h('input', { class: 'input', value: u.displayName });
  const cur = h('input', { class: 'input', type: 'password', autocomplete: 'current-password' });
  const next = h('input', { class: 'input', type: 'password', autocomplete: 'new-password', minLength: 10 });
  const again = h('input', { class: 'input', type: 'password', autocomplete: 'new-password' });
  return [
    card('Profile',
      field('User name', h('input', { class: 'input', value: u.username, disabled: true }), 'Used to sign in and by sync clients. It cannot be changed here.'),
      field('Display name', name),
      h('div', { class: 'card-foot' }, button('Save', async () => {
        try { await put('/account', { displayName: name.value }); await loadSession(); toast('Saved.'); redraw(); } catch (e) { showError(e); }
      }, { kind: 'primary' }))),
    card('Your own contact',
      me
        ? h('div', { class: 'me-row' }, avatar(me), h('div', {}, h('strong', {}, me.name || '(No name)'), h('a', { href: `#/c/${me.id}` }, 'Open contact')),
          h('span', { class: 'grow' }), button('Change', () => pickMe(redraw), { kind: 'text' }), button('Remove', async () => { await setMe(null); redraw(); }, { kind: 'text danger' }))
        : h('div', { class: 'card-foot start' }, button('Choose a contact', () => pickMe(redraw), { icon: 'user' })),
      h('p', { class: 'hint' }, 'Mark the contact that is you, and its photo becomes your picture here. To change the picture, change that contact\'s photo. Only the link is stored: the contact is not changed, and your user name, display name and password stay exactly as they are.')),
    card('Password',
      h('p', { class: 'hint' }, 'This password is for signing in here. Phones and other sync clients use their own sync passwords, which this does not change.'),
      h('form', { onsubmit: async (ev) => {
        ev.preventDefault();
        if (next.value !== again.value) return showError(new Error('The two new passwords differ.'));
        try {
          await post('/account/password', { current: cur.value, new: next.value });
          cur.value = next.value = again.value = '';
          toast('Password changed. Other browsers were signed out.');
        } catch (e) { showError(e); }
      } },
      field('Current password', cur), field('New password', next, 'At least 10 characters.'), field('New password, again', again),
      h('div', { class: 'card-foot' }, button('Change password', null, { kind: 'primary', type: 'submit' })))),
  ];
}

// Chooses the contact that is the signed-in person, from the open address book.
async function pickMe(redraw) {
  if (!state.loaded) await loadContacts();
  const search = h('input', { class: 'input', type: 'search', placeholder: 'Search contacts', 'aria-label': 'Search contacts' });
  const list = h('div', { class: 'pick-list' });
  let close = () => {};
  const draw = () => {
    const q = search.value.trim().toLowerCase();
    const found = sorted(state.contacts).filter((c) => !q || c.search.includes(q)).slice(0, 50);
    add(clear(list), found.length ? found.map((c) => h('button', {
      type: 'button', class: 'pick-row',
      onclick: async () => { close(); await setMe(c.id); redraw(); },
    }, avatar(c), h('span', {}, c.name || '(No name)'), h('span', { class: 'sub' }, c.emails[0] || c.phones[0] || '')))
      : h('p', { class: 'hint' }, state.contacts.length ? 'No contact matches.' : 'This address book has no contacts yet. Create one for yourself first.'));
  };
  search.oninput = draw;
  draw();
  const d = dialog({ title: 'Which contact is you?', body: [search, list], actions: [{ label: 'Cancel' }] });
  close = () => d.close();
  search.focus();
}

// ----------------------------------------------------------------- sync

function copyRow(label, value) {
  return h('div', { class: 'copy-row' }, h('span', {}, label), h('code', {}, value), iconButton('copy', `Copy ${label.toLowerCase()}`, () => copyText(value)));
}

// DAVx5 asks this when the account is added; the answer is easy to get wrong.
function groupAdvice() {
  return h('div', { class: 'advice' }, h('strong', {}, 'In DAVx5, choose "Groups are per-contact categories"'),
    h('p', {}, 'DAVx5 asks for a contact group method when you add the account. With this choice each contact carries its own labels, which is how Google exports them, so imported labels show up as groups on the phone. Pick it before the first sync and keep it.'));
}

async function sync(redraw) {
  const sec = await get('/account/security');
  const url = `${location.origin}/dav/`;
  const create = async () => {
    const label = await promptDialog('New sync password', 'Which device or app is it for?', '', 'Create', { hint: 'For example "Pixel phone" or "Thunderbird on laptop". One per device, so you can revoke each on its own.' });
    if (!label || !label.trim()) return;
    try {
      const res = await post('/account/app-passwords', { label });
      dialog({
        title: 'Your new sync password',
        body: [
          h('p', {}, 'Enter these in the sync app. The password is shown only this once.'),
          copyRow('Server address', url), copyRow('User name', res.username), copyRow('Password', res.password),
          h('p', { class: 'hint' }, 'It only works for syncing. It cannot sign in to this website, and you can revoke it at any time.'),
          groupAdvice(),
        ],
        actions: [{ label: 'Done', kind: 'primary' }],
        onclose: redraw,
      });
    } catch (e) { showError(e); }
  };
  return [
    card('Connect a phone or app',
      h('p', {}, 'Davit speaks CardDAV, so any CardDAV client can sync with it. On Android, use DAVx5:'),
      h('ol', { class: 'steps' },
        h('li', {}, 'Create a sync password below.'),
        h('li', {}, 'In DAVx5, add an account and choose ', h('strong', {}, 'Login with URL and user name'), '.'),
        h('li', {}, 'Enter the server address, your user name and the sync password.'),
        h('li', {}, 'Set the contact group method as below, then tick the address book to sync.')),
      copyRow('Server address', url), copyRow('User name', state.session.user.username),
      groupAdvice()),
    card('Sync passwords',
      table(['Device', 'Created', 'Last used', 'From', ''], sec.appPasswords.map((p) => [
        p.label, when(p.created, { time: false }), p.lastUsed ? when(p.lastUsed) : 'Never',
        p.lastIp ? h('span', { title: p.lastAgent }, `${p.lastIp}${p.lastAgent ? ` · ${p.lastAgent.split(/[/ ]/)[0]}` : ''}`) : '',
        button('Revoke', async () => {
          if (!await confirmDialog('Revoke sync password', `"${p.label}" will stop syncing until it gets a new password.`, 'Revoke', { danger: true })) return;
          try { await del(`/account/app-passwords/${p.id}`); redraw(); } catch (e) { showError(e); }
        }, { kind: 'text danger' }),
      ]), 'No sync passwords yet.'),
      h('div', { class: 'card-foot' }, button('Create sync password', create, { kind: 'primary', icon: 'plus' }))),
  ];
}

// ----------------------------------------------------------- dashboards

// Read-only keys for dashboards such as Homepage (docs/dashboard.md).
async function dashboards(redraw) {
  const { keys } = await get('/account/dashboard-keys');
  const base = `${location.origin}/api/dashboard`;
  const create = async () => {
    const label = await promptDialog('New dashboard key', 'Which dashboard is it for?', '', 'Create', { hint: 'For example "Homepage". One per dashboard, so you can revoke each on its own.' });
    if (!label || !label.trim()) return;
    try {
      const res = await post('/account/dashboard-keys', { label, timezone: TZ });
      dialog({
        title: 'Your new dashboard key',
        body: [
          h('p', {}, 'Put this in the dashboard\'s settings, sent as an X-Api-Key header. It is shown only this once.'),
          copyRow('Key', res.key), copyRow('Address', base),
          h('p', { class: 'hint' }, `It only reads this account's totals, today's events and birthdays, counted in ${TZ.replace(/_/g, ' ')}. It cannot sign in here, sync, or change anything, and you can revoke it at any time.`),
        ],
        actions: [{ label: 'Done', kind: 'primary' }],
        onclose: redraw,
      });
    } catch (e) { showError(e); }
  };
  return [
    card('What a dashboard can read',
      h('p', {}, 'A dashboard such as Homepage can show your contacts, today\'s events, what is coming up and birthdays. It reads them with a dashboard key from these addresses:'),
      copyRow('Totals', base), copyRow('Today', `${base}/today`), copyRow('Coming up', `${base}/upcoming`), copyRow('Birthdays', `${base}/birthdays`),
      h('p', { class: 'hint' }, 'Send the key as an X-Api-Key header, never in the address. Opened here, signed in, each address shows what a dashboard gets.')),
    card('Dashboard keys',
      table(['Dashboard', 'Time zone', 'Created', 'Last used', 'From', ''], keys.map((k) => [
        k.label, k.timezone.replace(/_/g, ' '), when(k.created, { time: false }), k.lastUsed ? when(k.lastUsed) : 'Never',
        k.lastIp ? h('span', { title: k.lastAgent }, k.lastIp) : '',
        button('Revoke', async () => {
          if (!await confirmDialog('Revoke dashboard key', `"${k.label}" will stop showing Davit until it gets a new key.`, 'Revoke', { danger: true })) return;
          try { await del(`/account/dashboard-keys/${k.id}`); redraw(); } catch (e) { showError(e); }
        }, { kind: 'text danger' }),
      ]), 'No dashboard keys yet.'),
      h('div', { class: 'card-foot' }, button('Create dashboard key', create, { kind: 'primary', icon: 'plus' }))),
  ];
}

// ------------------------------------------------------------- security

const ACTIONS = {
  login: 'Signed in', 'login-denied': 'Sign-in refused', logout: 'Signed out', 'sync-denied': 'Sync sign-in refused',
  'password-changed': 'Password changed', 'two-step-enabled': 'Two-step sign-in turned on', 'two-step-disabled': 'Two-step sign-in turned off',
  'recovery-code-used': 'Recovery code used', 'sync-password-created': 'Sync password created', 'sync-password-revoked': 'Sync password revoked',
  'session-ended': 'Browser signed out', 'dashboard-key-created': 'Dashboard key created', 'dashboard-key-revoked': 'Dashboard key revoked', 'feed-created': 'Calendar feed created', 'feed-revoked': 'Calendar feed revoked', import: 'Import', export: 'Export', 'backup-created': 'Backup created', 'backup-restored': 'Backup restored',
  'backup-downloaded': 'Backup downloaded', 'backup-deleted': 'Backup deleted', 'book-deleted': 'Address book deleted', 'trash-emptied': 'Trash emptied',
};

async function security(redraw) {
  const sec = await get('/account/security');
  const startTotp = async () => {
    let setup;
    try { setup = await post('/account/totp/start'); } catch (e) { return showError(e); }
    const code = h('input', { class: 'input', inputMode: 'numeric', autocomplete: 'one-time-code', placeholder: '123456' });
    dialog({
      title: 'Turn on two-step sign-in',
      body: [
        h('p', {}, 'Scan this with an authenticator app (Aegis, 2FAS, Google Authenticator, …), then enter the six-digit code it shows.'),
        h('img', { class: 'qr', alt: 'QR code for the authenticator app', src: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(setup.qr)}` }),
        copyRow('Or type this key', setup.secret),
        field('Code', code),
      ],
      actions: [{ label: 'Cancel' }, {
        label: 'Turn on', kind: 'primary',
        run: async () => {
          const res = await post('/account/totp/enable', { code: code.value });
          await loadSession();
          dialog({
            title: 'Save your recovery codes',
            body: [
              h('p', {}, 'If you lose the authenticator app, one of these signs you in instead. Each works once. Keep them somewhere safe; they are not shown again.'),
              h('pre', { class: 'codes' }, res.recovery.join('\n')),
              h('div', { class: 'card-foot' }, button('Copy', () => copyText(res.recovery.join('\n')), { icon: 'copy' })),
            ],
            actions: [{ label: 'I saved them', kind: 'primary' }],
            onclose: redraw,
          });
          return true;
        },
      }],
    });
    code.focus();
  };
  const stopTotp = async () => {
    const password = await promptDialog('Turn off two-step sign-in', 'Your password', '', 'Turn off', { type: 'password' });
    if (!password) return;
    try { await post('/account/totp/disable', { password }); await loadSession(); redraw(); } catch (e) { showError(e); }
  };
  return [
    card('Two-step sign-in',
      sec.totp
        ? [h('p', {}, icon('check'), ' On. Signing in here needs your password and a code from your authenticator app.'),
          h('p', { class: 'hint' }, `${sec.recoveryLeft} recovery code${sec.recoveryLeft === 1 ? '' : 's'} left. Sync passwords are not affected.`),
          h('div', { class: 'card-foot' }, button('Turn off', stopTotp, { kind: 'text danger' }))]
        : [h('p', {}, 'Adds a code from an authenticator app to your password when you sign in here. Phones keep syncing with their sync passwords.'),
          h('div', { class: 'card-foot' }, button('Turn on', startTotp, { kind: 'primary', icon: 'shield' }))]),
    card('Signed-in browsers',
      table(['Browser', 'Address', 'Signed in', 'Last active', ''], sec.sessions.map((s) => [
        h('span', { title: s.agent }, browserName(s.agent), s.current ? h('span', { class: 'chip' }, 'This one') : null),
        s.ip, when(s.created), when(s.lastSeen),
        s.current ? '' : button('Sign out', async () => { try { await del(`/account/sessions/${s.id}`); redraw(); } catch (e) { showError(e); } }, { kind: 'text danger' }),
      ]), 'No sessions.')),
    card('Recent activity',
      table(['When', 'What', 'Detail', 'Address', 'App'], sec.audit.map((a) => [
        when(a.ts), ACTIONS[a.action] || a.action, a.detail, a.ip, h('span', { title: a.agent }, browserName(a.agent)),
      ]), 'Nothing yet.')),
  ];
}

function browserName(agent) {
  if (!agent) return '';
  if (/DAVx5/i.test(agent)) return 'DAVx5';
  const m = /(Firefox|Edg|OPR|Chrome|Safari|Thunderbird)\/[\d.]+/.exec(agent);
  const names = { Edg: 'Edge', OPR: 'Opera' };
  const os = /Android/.test(agent) ? 'Android' : /iPhone|iPad/.test(agent) ? 'iOS' : /Windows/.test(agent) ? 'Windows' : /Mac OS/.test(agent) ? 'macOS' : /Linux/.test(agent) ? 'Linux' : '';
  if (!m) return agent.split(/[/ ]/)[0].slice(0, 24);
  return `${names[m[1]] || m[1]}${os ? ` on ${os}` : ''}`;
}

// ---------------------------------------------------------------- books

async function books(redraw) {
  const refresh = async () => { await loadSession(); changed(); await loadContacts(); redraw(); };
  return [card('Address books',
    h('p', { class: 'hint' }, 'Most people need one. A second is useful to keep, say, work contacts apart; sync clients list each separately.'),
    table(['Name', 'Sync address', ''], state.session.books.map((b) => [
      b.name + (b.id === state.bookId ? ' (open)' : ''),
      h('code', {}, `/dav/addressbooks/${state.session.user.username}/${b.slug}/`),
      h('span', { class: 'row-acts' },
        button('Rename', async () => {
          const name = await promptDialog('Rename address book', 'Name', b.name);
          if (!name || name === b.name) return;
          try { await put(`/books/${b.id}`, { name }); refresh(); } catch (e) { showError(e); }
        }, { kind: 'text' }),
        state.session.books.length > 1 ? button('Delete', async () => {
          if (!await confirmDialog('Delete address book', `Delete "${b.name}"? It must hold no contacts, and its trash must be empty too.`, 'Delete', { danger: true })) return;
          try {
            await del(`/books/${b.id}`);
            if (b.id === state.bookId) localStorage.removeItem('davit.book');
            refresh();
          } catch (e) { showError(e); }
        }, { kind: 'text danger' }) : null),
    ]), ''),
    h('div', { class: 'card-foot' }, button('New address book', async () => {
      const name = await promptDialog('New address book', 'Name', '', 'Create');
      if (!name || !name.trim()) return;
      try { await post('/books', { name }); refresh(); } catch (e) { showError(e); }
    }, { icon: 'plus' })))];
}

// -------------------------------------------------------------- backups

function size(bytes) {
  if (bytes >= 1073741824) return `${(bytes / 1073741824).toFixed(1)} GB`;
  return bytes > 1048576 ? `${(bytes / 1048576).toFixed(1)} MB` : `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

async function backups(redraw) {
  const data = await get('/backups');
  const askPassphrase = (why) => promptDialog('Encrypted backup', 'Passphrase', '', 'Continue', { type: 'password', hint: why });
  const restore = async (b, passphrase = '') => {
    if (b.encrypted && !data.encrypted && !passphrase) {
      passphrase = await askPassphrase('The server has no passphrase set, so enter the one this backup was made with.');
      if (!passphrase) return;
    }
    if (!await confirmDialog('Restore contacts', `Make your address books match ${b.name}? Contacts that are not in the backup move to the trash, so this can be undone. Your phone picks the result up on its next sync.`, 'Restore')) return;
    try {
      const r = await post('/backups/restore', { name: b.name, passphrase });
      await loadContacts();
      dialog({
        title: 'Restore finished',
        body: [h('p', {}, `${r.restored} restored, ${r.unchanged} already matched, ${r.removed} moved to the trash.`),
          r.failed.length ? h('div', { class: 'form-error' }, h('ul', {}, r.failed.map((f) => h('li', {}, f)))) : null],
        actions: [{ label: 'Show contacts', kind: 'primary', run: () => go('#/') }],
      });
    } catch (e) {
      // A backup made under an earlier passphrase: ask for that one.
      if (b.encrypted && !passphrase && /passphrase/i.test(e.message)) {
        const old = await askPassphrase('This backup does not open with the server\'s current passphrase. Enter the one it was made with.');
        if (old) return restore(b, old);
        return;
      }
      showError(e);
    }
  };
  const upload = h('input', {
    type: 'file', hidden: true, accept: '.zip,.age',
    onchange: async () => {
      if (!upload.files[0]) return;
      try { await api('POST', '/backups/upload', upload.files[0], { raw: true }); toast('Backup uploaded. Choose Restore to use it.'); redraw(); } catch (e) { showError(e); }
    },
  });
  return [card('Backups',
    h('p', {}, data.everyHours > 0
      ? `A backup is made automatically every ${data.everyHours} hours; the newest ${data.keep} automatic ones are kept. `
      : 'Automatic backups are off. ',
    data.encrypted ? 'Backups are encrypted with the passphrase from the server settings.' : 'Backups are not encrypted (no passphrase is set on the server).'),
    h('p', { class: 'hint' }, 'Each backup holds the whole database and every contact as a plain vCard file. Restoring here brings back your contacts; replacing the whole database is done with "davit restore" on the server.'),
    table(['Backup', 'Made', 'Size', ''], data.backups.map((b) => [
      h('span', {}, b.name, b.encrypted ? h('span', { class: 'chip' }, 'Encrypted') : null), when(b.created), size(b.size),
      h('span', { class: 'row-acts' },
        button('Restore', () => restore(b), { kind: 'text' }),
        button('Download', () => download(`/api/backups/${encodeURIComponent(b.name)}`), { kind: 'text' }),
        button('Delete', async () => {
          if (!await confirmDialog('Delete backup', `Delete ${b.name}?`, 'Delete', { danger: true })) return;
          try { await del(`/backups/${encodeURIComponent(b.name)}`); redraw(); } catch (e) { showError(e); }
        }, { kind: 'text danger' })),
    ]), 'No backups yet.'),
    h('div', { class: 'card-foot' },
      button('Back up now', async (ev) => {
        const b = ev.currentTarget;
        b.disabled = true;
        try { await post('/backups'); toast('Backup made.'); } catch (e) { showError(e); }
        redraw();
      }, { kind: 'primary', icon: 'archive' }),
      button('Upload a backup', () => upload.click(), { icon: 'upload' }), upload)),
  card('Encryption passphrase',
    h('p', {}, data.encrypted
      ? 'Backups are encrypted. The passphrase is kept in the server\'s settings file and is deliberately not shown here.'
      : 'No passphrase is set, so backups are plain zip files that anyone who gets one can read.'),
    h('ul', { class: 'notes' },
      h('li', {}, h('strong', {}, 'Where it lives: '), 'the line ', h('code', {}, 'DAVIT_BACKUP_PASSPHRASE=…'), ' in ', h('code', {}, '/etc/davit.env'), ' on the server (the settings file of a standard install). Only root and the Davit service can read that file.'),
      h('li', {}, h('strong', {}, 'To set or change it: '), 'edit that line, then run ', h('code', {}, 'systemctl restart davit'), '. The file is read only when the service starts.'),
      h('li', {}, h('strong', {}, 'Keep your own copy'), ', in a password manager or on paper. An encrypted backup cannot be opened without it, by anyone. If the server is lost, the settings file is lost with it.'),
      h('li', {}, h('strong', {}, 'Changing it affects new backups only. '), 'Older ones still need the passphrase they were made with (Restore asks for it), and backups made before any passphrase was set stay unencrypted until you delete them.'),
      h('li', {}, h('strong', {}, 'Outside Davit: '), 'an encrypted backup is a standard age file. ', h('code', {}, 'age -d -o backup.zip davit-….zip.age'), ' opens it on any computer with the age tool.')))];
}

// --------------------------------------------------------------- server

// One gauge: how much of a limit is used. Amber from 70%, red from 90%.
function gauge(g) {
  const part = g.limit > 0 ? g.value / g.limit : 0;
  const level = part >= 0.9 ? 'full' : part >= 0.7 ? 'near' : 'fine';
  const percent = Math.min(100, Math.round(part * 100));
  const bar = h('div', { class: `gauge-bar ${level}`, role: 'meter', 'aria-valuemin': 0, 'aria-valuemax': 100, 'aria-valuenow': percent, 'aria-label': g.name },
    h('span', { class: `w${Math.max(1, Math.round(percent / 2) * 2)}` }));
  return h('div', { class: 'gauge' },
    h('div', { class: 'gauge-head' }, h('strong', {}, g.name), h('span', {}, `${size(g.value)} of ${size(g.limit)} · ${percent}%`)),
    bar,
    h('p', { class: 'hint' }, g.detail, level === 'fine' ? '' : ` ${level === 'full' ? 'This is at its limit. ' : 'This is getting close. '}${g.advice}`));
}

async function server() {
  const data = await get('/server');
  const st = data.status;
  const direct = data.libraries.filter((l) => l.direct);
  const indirect = data.libraries.filter((l) => !l.direct);
  const adv = data.advisories;
  const open = adv.list.filter((a) => !a.note);
  const kinds = { vulnerability: 'Security flaw', unmaintained: 'No longer maintained', unsound: 'Can misbehave', yanked: 'Withdrawn by its author' };
  const checked = adv.checked ? new Date(adv.checked).toLocaleDateString(undefined, { year: 'numeric', month: 'long', day: 'numeric' }) : null;
  return [
    card('How full is the server',
      h('p', { class: 'hint' }, `Davit ${data.version} holds ${st.contacts} contact${st.contacts === 1 ? '' : 's'}. Each bar shows how much of a limit is in use; a bar turns amber at 70% and red at 90%, with what to do about it.`),
      st.gauges.map(gauge)),
    card('Known problems in libraries',
      !checked
        ? h('p', {}, 'This build was made without a check. Deploy with deploy/push.sh on a machine that has cargo-audit installed to include one.')
        : [
          h('p', {}, adv.list.length === 0 ? `None, as of ${checked}.`
            : open.length === 0 ? `${adv.list.length} listed as of ${checked}; none affects Davit. The reason is given with each.`
              : `${open.length} of ${adv.list.length} listed as of ${checked} ${open.length === 1 ? 'has' : 'have'} not been assessed yet. Update Davit, or report it.`),
          adv.list.length ? table(['Library', 'Problem', 'Effect on Davit'], adv.list.map((a) => [
            h('span', {}, h('strong', {}, a.library), ` ${a.version}`),
            h('span', {}, `${kinds[a.kind] || a.kind}: ${a.title} `, a.url ? h('a', { href: a.url, target: '_blank', rel: 'noreferrer noopener' }, a.id) : a.id),
            a.note ? a.note : h('span', { class: 'chip warn' }, 'Not assessed'),
          ]), '') : null,
          h('p', { class: 'hint' }, 'Davit is built from open-source libraries. This list comes from the public RustSec advisory database and was read when this version was built; it does not update by itself. A new deploy brings a new check.'),
        ]),
    card('Libraries',
      h('p', { class: 'hint' }, `${direct.length} libraries Davit uses directly, and ${indirect.length} more that those bring along.`),
      table(['Library', 'Version'], direct.map((l) => [l.name, l.version]), ''),
      h('details', { class: 'more-libs' }, h('summary', {}, `Show the other ${indirect.length}`),
        table(['Library', 'Version'], indirect.map((l) => [l.name, l.version]), ''))),
  ];
}

// --------------------------------------------------------------- people

// A form in a dialog. `fields` are [key, label, type, hint]; resolves with
// the values, or null when cancelled. Every change to someone else's
// account asks for the administrator's own password, so it is always last.
function accountForm(title, intro, fields, okLabel, danger = false) {
  return new Promise((resolve) => {
    let answer = null;
    const inputs = {};
    const all = [...fields, ['confirm', 'Your own password', 'password', 'To confirm it is you making this change.']];
    const form = h('form', { onsubmit: (ev) => { ev.preventDefault(); collect(); d.close(); } },
      intro ? h('p', {}, intro) : null,
      all.map(([key, label, type, hint]) => {
        inputs[key] = h('input', { class: 'input', type, autocomplete: type === 'password' ? (key === 'confirm' ? 'current-password' : 'new-password') : 'off', spellcheck: false, required: true });
        return field(label, inputs[key], hint);
      }),
      h('button', { type: 'submit', hidden: true }));
    const collect = () => { answer = Object.fromEntries(Object.entries(inputs).map(([k, el]) => [k, el.value])); };
    const d = dialog({
      title, body: form, onclose: () => resolve(answer),
      actions: [{ label: 'Cancel' }, { label: okLabel, kind: danger ? 'danger' : 'primary', run: collect }],
    });
    inputs[all[0][0]].focus();
  });
}

async function people(redraw) {
  const data = await get('/users');
  const act = async (run, done) => {
    try { const r = await run(); toast(typeof done === 'function' ? done(r) : done); redraw(); } catch (e) { showError(e); }
  };
  const add_ = async () => {
    const v = await accountForm('Add an account', 'The person signs in with this user name and password, and can change the password afterwards.', [
      ['username', 'User name', 'text', 'Lower-case letters, digits, "-", "_" and "."; it becomes part of their sync address.'],
      ['password', 'Their password', 'password', 'At least 10 characters.'],
    ], 'Add account');
    if (v) act(() => post('/users', v), `Account ${v.username.trim().toLowerCase()} created.`);
  };
  const setPassword = async (u) => {
    const v = await accountForm(`New password for ${u.username}`, 'Their browsers are signed out. Phones keep syncing: sync passwords are separate and not changed.', [
      ['password', 'New password', 'password', 'At least 10 characters.'],
    ], 'Set password');
    if (v) act(() => post(`/users/${u.id}/password`, v), 'Password set.');
  };
  const twoStepOff = async (u) => {
    const v = await accountForm(`Turn off two-step sign-in for ${u.username}`, 'For someone who lost their authenticator and recovery codes. They can turn it on again after signing in.', [], 'Turn off', true);
    if (v) act(() => post(`/users/${u.id}/two-step-off`, v), 'Two-step sign-in is off for that account.');
  };
  const remove = async (u) => {
    const v = await accountForm(`Delete ${u.username}`, `This removes the account and its ${u.contacts} contact${u.contacts === 1 ? '' : 's'}, its trash and its history, and stops its phones syncing. A backup is made first; that backup is the only way back.`, [
      ['username', `Type ${u.username} to confirm`, 'text', ''],
    ], 'Delete account', true);
    if (v) act(() => api('DELETE', `/users/${u.id}`, v), (r) => `Account deleted. Backup made first: ${r.backup}`);
  };
  return [
    card('Accounts',
      h('p', { class: 'hint' }, 'Each account is separate: its own sign-in, address books, sync passwords and trash. As administrator you can add and remove accounts and help someone back in, but you cannot see their contacts here.'),
      table(['User name', 'Contacts', 'Phones', 'Last active', ''], data.users.map((u) => [
        h('span', {}, h('strong', {}, u.username), u.displayName && u.displayName !== u.username ? ` ${u.displayName}` : '',
          u.id === data.you ? h('span', { class: 'chip' }, 'You') : null, u.admin ? h('span', { class: 'chip' }, 'Administrator') : null,
          u.twoStep ? h('span', { class: 'chip' }, 'Two-step') : null),
        String(u.contacts), String(u.syncPasswords), u.lastActive ? when(u.lastActive) : 'Never',
        u.id === data.you ? h('span', { class: 'hint' }, 'Under Account and Security') : h('span', { class: 'row-acts' },
          button('Set password', () => setPassword(u), { kind: 'text' }),
          u.twoStep ? button('Two-step off', () => twoStepOff(u), { kind: 'text' }) : null,
          button('Delete', () => remove(u), { kind: 'text danger' })),
      ]), ''),
      h('div', { class: 'card-foot' }, button('Add an account', add_, { kind: 'primary', icon: 'plus' }))),
    card('Good to know',
      h('ul', { class: 'notes' },
        h('li', {}, h('strong', {}, 'Backups hold every account. '), 'Whoever can open a backup can read everyone\'s contacts, so the backup passphrase protects all of them.'),
        h('li', {}, h('strong', {}, 'A separate account for a separate set of contacts. '), 'An account with only a few contacts, synced into a separate profile on a phone, lets apps in that profile see just those few. The sync guide explains how.'),
        h('li', {}, h('strong', {}, 'Copying contacts to another account: '), 'export them here (select them, then Export), sign in as the other account and import the file.'))),
  ];
}

// ------------------------------------------------------------- calendar

// Colour themes: Davit's accent colours, light and dark, from app.css.
const THEMES = [
  ['teal', 'Teal', '#0f766e', '#d9efeb'], ['ocean', 'Ocean', '#1a6fd1', '#dce9fb'], ['forest', 'Forest', '#2e7d32', '#dcefdc'],
  ['plum', 'Plum', '#7b3fa0', '#efe3f6'], ['sunset', 'Sunset', '#c2410c', '#fde8dc'], ['rose', 'Rose', '#be185d', '#fce7f0'], ['slate', 'Slate', '#475569', '#e2e8f0'],
];

async function appearance(redraw) {
  const theme = h('select', { class: 'input', onchange: () => { localStorage.setItem('davit.theme', theme.value); window.dispatchEvent(new Event('davit:theme')); } },
    [['system', 'Match my device'], ['light', 'Light'], ['dark', 'Dark']].map(([v, t]) => h('option', { value: v, selected: (localStorage.getItem('davit.theme') || 'system') === v }, t)));
  const current = setting('accent', 'teal');
  const themes = h('div', { class: 'theme-picks', role: 'radiogroup', 'aria-label': 'Colour theme' }, THEMES.map(([key, label, strong, soft]) => {
    const pick = h('button', {
      type: 'button', role: 'radio', 'aria-checked': String(key === current), class: `theme-pick${key === current ? ' on' : ''}`,
      onclick: async () => { await saveSettings({ accent: key }); redraw(); },
    }, h('span', { class: 'theme-sample' }, h('span', { class: 'a' }), h('span', { class: 'b' }), h('span', { class: 'c' })), h('span', {}, label));
    const [a, b, c] = pick.querySelectorAll('.theme-sample span');
    a.style.background = strong;
    b.style.background = soft;
    c.style.background = strong;
    return pick;
  }));
  const sample = (h12) => (h12 ? '2:30pm' : '14:30');
  const clock = h('select', { class: 'input', onchange: async () => { await saveSettings({ clock: clock.value }); redraw(); } },
    [['auto', `Match my device (${sample(['h11', 'h12'].includes(new Intl.DateTimeFormat(undefined, { hour: 'numeric' }).resolvedOptions().hourCycle))})`], ['12', '12-hour (2:30pm)'], ['24', '24-hour (14:30)']]
      .map(([v, t]) => h('option', { value: v, selected: setting('clock', 'auto') === v }, t)));
  const start = h('select', { class: 'input', 'aria-label': 'Open Davit on', onchange: () => saveSettings({ startApp: start.value }) },
    [['contacts', 'Contacts'], ['calendar', 'Calendar']].map(([v, t]) => h('option', { value: v, selected: setting('startApp', 'contacts') === v }, t)));
  return [
    card('Start page', field('Open Davit on', start, 'Where Davit opens when you go to its address. A link to a particular page still opens that page. It follows your account.')),
    card('Colour theme',
      h('p', { class: 'hint' }, 'The accent colour of all of Davit, contacts and calendar, in light and dark mode. It follows your account, so every browser shows the same.'),
      themes),
    card('Light or dark', field('Mode', theme, 'Remembered on this device.')),
    card('Time format', field('Show times as', clock, 'In the calendar, the event editor, notifications and lists. It follows your account.')),
  ];
}

async function contacts() {
  const sort = h('select', { class: 'input', onchange: () => saveSettings({ sort: sort.value }) },
    [['given', 'First name'], ['family', 'Last name']].map(([v, t]) => h('option', { value: v, selected: setting('sort', 'given') === v }, t)));
  return [card('Contact list', field('Sort contacts by', sort))];
}

async function calendar() {
  const select = (key, fallback, options, label, hint) => {
    const el = h('select', { class: 'input', onchange: () => saveSettings({ [key]: Number(el.value) }) },
      options.map(([v, t]) => h('option', { value: v, selected: Number(setting(key, fallback)) === v }, t)));
    return field(label, el, hint);
  };
  const pictures = h('input', { type: 'checkbox', checked: setting('pictures', true) !== false, onchange: () => saveSettings({ pictures: pictures.checked }) });
  // Working hours: shaded outside them in the day and week views. Events
  // can still be put anywhere.
  const shade = h('input', { type: 'checkbox', checked: setting('workHours', true) !== false });
  const from = timeField(setting('workStart', '09:00'), { label: 'Working day starts' });
  const to = timeField(setting('workEnd', '17:00'), { label: 'Working day ends' });
  const days = setting('workDays', [1, 2, 3, 4, 5]);
  const dayBoxes = h('div', { class: 'day-toggles' }, [0, 1, 2, 3, 4, 5, 6].map((n) => h('button', {
    type: 'button', class: 'day-toggle', 'aria-pressed': String(days.includes(n)), title: new Date(2026, 1, 1 + n).toLocaleDateString(undefined, { weekday: 'long' }),
    onclick: (ev) => { ev.currentTarget.setAttribute('aria-pressed', String(ev.currentTarget.getAttribute('aria-pressed') !== 'true')); saveHours(); },
  }, new Date(2026, 1, 1 + n).toLocaleDateString(undefined, { weekday: 'narrow' }))));
  const hoursRow = h('div', { class: 'hours-row' }, from, h('span', {}, 'to'), to);
  const note = h('p', { class: 'form-error', hidden: true });
  const saveHours = () => {
    note.hidden = true;
    if (from.value && to.value && from.value >= to.value) { note.textContent = 'The working day must end after it starts.'; note.hidden = false; return; }
    const chosen = [...dayBoxes.querySelectorAll('.day-toggle')].map((b, n) => (b.getAttribute('aria-pressed') === 'true' ? n : -1)).filter((n) => n >= 0);
    saveSettings({ workHours: shade.checked, workStart: from.value || '09:00', workEnd: to.value || '17:00', workDays: chosen });
    hoursRow.hidden = !shade.checked;
    dayBoxes.hidden = !shade.checked;
  };
  for (const el of [shade, from, to]) el.onchange = saveHours;
  hoursRow.hidden = dayBoxes.hidden = !shade.checked;
  return [
    card('Calendar',
      select('weekStart', 0, [[0, 'Sunday'], [1, 'Monday'], [6, 'Saturday']], 'Week starts on'),
      select('eventLength', 60, [[15, '15 minutes'], [30, '30 minutes'], [45, '45 minutes'], [60, '1 hour'], [90, '1½ hours'], [120, '2 hours']], 'Length of a new event'),
      h('label', { class: 'check' }, pictures, h('span', {}, 'Pictures on event cards (birthdays, flights, trips…)'))),
    card('Working hours',
      h('p', { class: 'hint' }, 'Hours outside them are shaded in the day and week views, so the working day stands out. You can still put events at any time.'),
      h('label', { class: 'check' }, shade, h('span', {}, 'Shade the hours outside my working hours')),
      hoursRow, dayBoxes, note),
  ];
}

async function subscriptions(redraw) {
  await loadCalendars();
  return [card('Subscribed calendars',
    h('p', { class: 'hint' }, 'Calendars published on the web by address (.ics or webcal://): a family calendar kept at Google, Outlook or iCloud, public holidays, a team\'s schedule. Davit shows them and keeps them up to date; it cannot change them. An event can be copied into your own calendar.'),
    table(['Calendar', 'Updated', 'Checks', ''], cal.subs.map((s) => [
      h('span', {}, h('strong', {}, s.name), s.error ? h('span', { class: 'form-error inline' }, ` ${s.error}`) : null),
      s.updated ? when(s.updated) : '—',
      { 1: 'Hourly', 3: 'Every 3 h', 6: 'Every 6 h', 12: 'Every 12 h', 24: 'Daily', 168: 'Weekly' }[s.everyHours] || '',
      h('span', { class: 'row-acts' },
        button('Refresh', () => refreshSub(s, redraw), { kind: 'text' }),
        button('Edit', () => subSettings(s, redraw), { kind: 'text' }),
        button('Unsubscribe', () => unsubscribe(s, redraw), { kind: 'text danger' })),
    ]), 'None yet.'),
    h('div', { class: 'card-foot' }, button('Subscribe by address', () => subscribeDialog(redraw), { kind: 'primary', icon: 'plus' })))];
}

// Calendars at a private address, for programs that take nothing but an
// address (docs/feeds.md).
function createFeed(calendars, redraw) {
  const name = h('input', { class: 'input', placeholder: 'For example "Homepage"', maxLength: 80 });
  const every = h('input', { type: 'checkbox', checked: true });
  const picks = calendars.map((c) => ({ id: c.id, name: c.name, box: h('input', { type: 'checkbox' }) }));
  const some = h('div', { class: 'feed-calendars', hidden: true }, picks.map((x) => h('label', { class: 'check' }, x.box, h('span', {}, x.name))));
  const birthdays = h('input', { type: 'checkbox', checked: true });
  const birthdayRow = h('label', { class: 'check' }, birthdays, h('span', {}, 'Birthdays and anniversaries from my contacts'));
  const detail = h('select', { class: 'input' }, h('option', { value: 'full' }, 'Title, place and description'), h('option', { value: 'busy' }, 'Only that I am busy'));
  every.onchange = () => { some.hidden = every.checked; };
  detail.onchange = () => { birthdayRow.hidden = detail.value === 'busy'; };
  dialog({
    title: 'New calendar feed',
    body: [
      field('Which program is it for?', name, 'One feed per program, so you can revoke each on its own.'),
      h('label', { class: 'check' }, every, h('span', {}, 'All my calendars, later ones too')), some, birthdayRow,
      field('What it shows', detail, 'Guests, reminders and attachments are never included. An event marked private shows as busy.'),
    ],
    actions: [{ label: 'Cancel' }, {
      label: 'Create', kind: 'primary',
      run: async () => {
        const res = await post('/feeds', { label: name.value, calendars: every.checked ? null : picks.filter((x) => x.box.checked).map((x) => x.id), birthdays: birthdays.checked, busyOnly: detail.value === 'busy' });
        dialog({
          title: 'Your new calendar feed',
          body: [
            h('p', {}, 'Give the program this address. It is shown only this once.'),
            copyRow('Address', `${location.origin}${res.path}`),
            h('p', { class: 'hint' }, 'The address works like a password: anyone who has it, and can reach Davit, can read the feed. It changes nothing and opens nothing else, and you can revoke it at any time.'),
          ],
          actions: [{ label: 'Done', kind: 'primary' }],
          onclose: redraw,
        });
      },
    }],
  });
  name.focus();
}

async function feeds(redraw) {
  const [data, { calendars }] = await Promise.all([get('/feeds'), get('/calendars')]);
  const names = new Map(calendars.map((c) => [c.id, c.name]));
  const holds = (f) => [f.everyCalendar ? 'All calendars' : f.calendars.map((id) => names.get(id)).filter(Boolean).join(', '), f.birthdays ? 'birthdays' : '', f.busyOnly ? 'busy only' : ''].filter(Boolean).join(' · ') || 'Nothing: its calendars were deleted';
  return [card('Calendar feeds',
    h('p', { class: 'hint' }, 'A feed is a private address where a program can read your calendars, such as the calendar on a Homepage dashboard. It is read-only. Phones do not need one: they sync.'),
    table(['Feed', 'Shows', 'Created', 'Last read', 'From', ''], data.feeds.map((f) => [
      f.label, holds(f), when(f.created, { time: false }), f.lastUsed ? when(f.lastUsed) : 'Never',
      f.lastIp ? h('span', { title: f.lastAgent }, f.lastIp) : '',
      button('Revoke', async () => {
        if (!await confirmDialog('Revoke calendar feed', `"${f.label}" can no longer read your calendars. Its address stops working for good.`, 'Revoke', { danger: true })) return;
        try { await del(`/feeds/${f.id}`); redraw(); } catch (e) { showError(e); }
      }, { kind: 'text danger' }),
    ]), 'No feeds yet.'),
    h('div', { class: 'card-foot' }, button('Create feed', () => createFeed(calendars, redraw), { kind: 'primary', icon: 'plus' })))];
}

// Mail providers' settings, so most people only type their address and
// an app password. Any other provider: "Other", and its own settings.
const PROVIDERS = [
  ['gmail', 'Gmail', { smtpHost: 'smtp.gmail.com', smtpPort: 587, smtpSecurity: 'starttls', imapHost: 'imap.gmail.com', imapPort: 993 },
    'Use an app password, not your Google password: Google Account → Security → 2-Step Verification (must be on) → App passwords.'],
  ['icloud', 'iCloud Mail', { smtpHost: 'smtp.mail.me.com', smtpPort: 587, smtpSecurity: 'starttls', imapHost: 'imap.mail.me.com', imapPort: 993 },
    'Use an app-specific password: account.apple.com → Sign-In and Security → App-Specific Passwords.'],
  ['yahoo', 'Yahoo Mail', { smtpHost: 'smtp.mail.yahoo.com', smtpPort: 465, smtpSecurity: 'tls', imapHost: 'imap.mail.yahoo.com', imapPort: 993 },
    'Use an app password: Yahoo Account Security → Generate app password.'],
  ['fastmail', 'Fastmail', { smtpHost: 'smtp.fastmail.com', smtpPort: 465, smtpSecurity: 'tls', imapHost: 'imap.fastmail.com', imapPort: 993 },
    'Use an app password: Settings → Privacy & Security → Manage app passwords and access.'],
  ['outlook', 'Outlook.com / Hotmail', { smtpHost: 'smtp-mail.outlook.com', smtpPort: 587, smtpSecurity: 'starttls', imapHost: 'outlook.office365.com', imapPort: 993 },
    'Microsoft is turning off app passwords for Outlook.com. If the test below is refused, Outlook cannot be used this way; another address can.'],
  ['other', 'Other', null, 'Your provider\'s settings for mail programs: an outgoing (SMTP) and, to read replies, an incoming (IMAP) server.'],
];

async function invitations(redraw) {
  const [data, calendars] = await Promise.all([get('/mail'), get('/calendars')]);
  const s = data.settings || { name: state.session.user.displayName || '', address: '', smtpHost: '', smtpPort: 587, smtpSecurity: 'starttls', imapHost: '', imapPort: 993, username: '', readReplies: true, addInvitations: true, inviteCalendar: null };
  const guess = PROVIDERS.find(([, , p]) => p && p.smtpHost === s.smtpHost);
  const provider = h('select', { class: 'input' }, PROVIDERS.map(([k, l]) => h('option', { value: k, selected: guess ? guess[0] === k : (data.configured ? k === 'other' : k === 'gmail') }, l)));
  const help = h('p', { class: 'hint' });
  const name = h('input', { class: 'input', value: s.name, placeholder: 'Your name, as guests see it' });
  const address = h('input', { class: 'input', type: 'email', value: s.address, placeholder: 'you@example.com', autocomplete: 'email' });
  const secret = h('input', { class: 'input', type: 'password', autocomplete: 'new-password', placeholder: data.configured ? 'Saved; type a new one to change it' : 'App password' });
  const smtpHost = h('input', { class: 'input', value: s.smtpHost });
  const smtpPort = h('input', { class: 'input num', type: 'number', value: s.smtpPort });
  const smtpSecurity = h('select', { class: 'input' }, [['starttls', 'STARTTLS (usually port 587)'], ['tls', 'TLS (usually port 465)']].map(([v, l]) => h('option', { value: v, selected: s.smtpSecurity === v }, l)));
  const imapHost = h('input', { class: 'input', value: s.imapHost, placeholder: 'Leave empty not to read replies' });
  const imapPort = h('input', { class: 'input num', type: 'number', value: s.imapPort });
  const username = h('input', { class: 'input', value: s.username, placeholder: 'Usually your address' });
  const replies = h('input', { type: 'checkbox', checked: s.readReplies });
  const invites = h('input', { type: 'checkbox', checked: s.addInvitations });
  const target = h('select', { class: 'input' }, calendars.calendars.map((c) => h('option', { value: c.id, selected: c.id === s.inviteCalendar }, c.name)));
  const servers = h('div', { class: 'server-fields' },
    field('Outgoing server (SMTP)', h('div', { class: 'pair' }, smtpHost, smtpPort)), field('Encryption', smtpSecurity),
    field('Incoming server (IMAP, TLS)', h('div', { class: 'pair' }, imapHost, imapPort)), field('User name', username));
  const pick = () => {
    const p = PROVIDERS.find(([k]) => k === provider.value);
    help.textContent = p[3];
    servers.hidden = !!p[2];
    if (p[2]) {
      smtpHost.value = p[2].smtpHost; smtpPort.value = p[2].smtpPort; smtpSecurity.value = p[2].smtpSecurity;
      imapHost.value = p[2].imapHost; imapPort.value = p[2].imapPort;
    }
  };
  provider.onchange = pick;
  pick();
  const status = h('div', { class: 'mail-status' });
  if (data.configured) {
    add(status, data.settings.checkError ? h('p', { class: 'form-error' }, `Last check of the inbox failed: ${data.settings.checkError}`)
      : data.settings.checked ? h('p', { class: 'hint' }, `Inbox last checked ${when(data.settings.checked)}.`) : null);
  }
  const save = async () => {
    try {
      await put('/mail', {
        name: name.value, address: address.value, secret: secret.value, username: username.value || address.value,
        smtpHost: smtpHost.value, smtpPort: Number(smtpPort.value), smtpSecurity: smtpSecurity.value,
        imapHost: imapHost.value, imapPort: Number(imapPort.value) || 993,
        readReplies: replies.checked, addInvitations: invites.checked, inviteCalendar: Number(target.value) || null,
      });
      toast('Mail settings saved.');
      redraw();
    } catch (e) { showError(e); }
  };
  const test = async (ev) => {
    const b = ev.currentTarget;
    b.disabled = true;
    try {
      const r = await post('/mail/test', {});
      const lines = [r.sent ? `A test message went to ${address.value}.` : `Sending failed: ${r.sendError}`];
      if (r.received !== null) lines.push(r.received ? 'Signing in to the inbox worked.' : `Reading the inbox failed: ${r.receiveError}`);
      toast(lines.join(' '), { error: !r.sent || r.received === false, ms: 12000 });
    } catch (e) { showError(e); }
    b.disabled = false;
  };
  const check = async (ev) => {
    const b = ev.currentTarget;
    b.disabled = true;
    try {
      const r = (await post('/mail/check', {})).checked;
      toast(`Inbox checked: ${r.replies} repl${r.replies === 1 ? 'y' : 'ies'}, ${r.invitations} invitation${r.invitations === 1 ? '' : 's'}, ${r.cancellations} cancellation${r.cancellations === 1 ? '' : 's'}.`);
      redraw();
    } catch (e) { showError(e); }
    b.disabled = false;
  };
  return [
    card('Sending invitations',
      h('p', { class: 'hint' }, 'Guests get invitations from your own email address, which their calendar (Gmail, Outlook, Apple and others) shows with Yes, No and Maybe. Davit sends through your provider using an app password, a password made for one program, which you can revoke at the provider at any time.'),
      field('Email provider', provider), help,
      field('Your name', name), field('Your address', address), field('App password', secret, 'Stored sealed with a key kept beside the database, never in backups. After restoring onto a new server, enter it again.'),
      servers,
      h('div', { class: 'card-foot' }, button('Save', save, { kind: 'primary' }), data.configured ? button('Send a test', test) : null)),
    card('Replies and invitations to you',
      h('p', { class: 'hint' }, 'With an incoming server set, Davit reads new messages in your inbox every ten minutes, without marking them read, and acts on calendar messages only: from the guest they name, or from the organiser.'),
      h('label', { class: 'check' }, replies, h('span', {}, 'Record guests\' answers to my invitations')),
      h('label', { class: 'check' }, invites, h('span', {}, 'Add invitations I receive to my calendar (and mark cancelled ones)')),
      field('Add them to', target),
      status,
      data.configured ? h('div', { class: 'card-foot' }, button('Check now', check), button('Remove mail settings', async () => {
        if (!await confirmDialog('Remove mail settings', 'Davit will stop sending invitations and reading replies. Events and guests stay as they are.', 'Remove', { danger: true })) return;
        try { await del('/mail'); redraw(); } catch (e) { showError(e); }
      }, { kind: 'text danger' })) : null),
  ];
}

async function notifications(redraw) {
  const stateNow = notifyState();
  const on = h('input', { type: 'checkbox', checked: notifyPrefs.enabled(), onchange: () => { notifyPrefs.setEnabled(on.checked); redraw(); } });
  const sound = h('input', { type: 'checkbox', checked: notifyPrefs.sound(), onchange: () => { notifyPrefs.setSound(sound.checked); if (sound.checked) chime(); } });
  const select = (key, fallback, options, label, hint) => {
    const el = h('select', { class: 'input', onchange: () => saveSettings({ [key]: Number(el.value) }) },
      options.map(([v, t]) => h('option', { value: v, selected: Number(setting(key, fallback)) === v }, t)));
    return field(label, el, hint);
  };
  const bdays = h('input', { type: 'checkbox', checked: notifyPrefs.birthdays(), onchange: () => saveSettings({ birthdayReminders: bdays.checked }) });
  const bdayTime = timeField(notifyPrefs.birthdayTime(), { label: 'Birthday reminder time', onchange: () => saveSettings({ birthdayTime: bdayTime.value || '09:00' }) });
  const toPhone = h('input', { type: 'checkbox', checked: setting('birthdayCalendar', false), onchange: async () => { await saveSettings({ birthdayCalendar: toPhone.checked }); redraw(); } });
  const phoneAlarm = h('input', { type: 'checkbox', checked: setting('birthdayAlarm', true), onchange: async () => { await saveSettings({ birthdayAlarm: phoneAlarm.checked }); redraw(); } });
  const permission = {
    granted: h('p', { class: 'hint ok-line' }, 'This browser shows Davit\'s notifications.'),
    denied: h('p', { class: 'form-error' }, 'This browser blocks Davit\'s notifications. Allow them in the site settings (the lock or icon beside the address), then reload. Until then reminders appear inside the page.'),
    unavailable: h('p', { class: 'form-error' }, window.isSecureContext ? 'This browser cannot show notifications.' : 'Browsers only allow notifications on an HTTPS address. Open Davit through its https:// address to turn them on; until then reminders appear inside the page.'),
    default: h('div', { class: 'card-foot start' }, button('Allow notifications in this browser', async () => { await askPermission(); redraw(); }, { kind: 'primary', icon: 'bell' })),
  }[stateNow];
  return [
    card('In this browser',
      h('p', { class: 'hint' }, 'While Davit is open in a tab, an event\'s notifications appear on this computer. Your phone shows them by itself, through its calendar app.'),
      h('label', { class: 'check' }, on, h('span', {}, 'Show reminders while Davit is open')),
      on.checked ? h('div', { class: 'permission' }, permission) : null,
      h('label', { class: 'check' }, sound, h('span', {}, 'Play a soft chime')),
      h('div', { class: 'card-foot start' }, button('Show a test notification', () => show('Davit', 'Notifications work in this browser.', null, null)))),
    card('New events',
      select('reminder', 10, [[-1, 'None'], [0, 'At the start'], [5, '5 minutes before'], [10, '10 minutes before'], [15, '15 minutes before'], [30, '30 minutes before'], [60, '1 hour before'], [1440, '1 day before']], 'Timed events', 'Each event can have its own; this is what a new one starts with.'),
      select('allDayReminder', -1, [[-1, 'None'], [900, 'The day before at 9:00'], [420, 'The day before at 17:00'], [2340, 'Two days before at 9:00'], [10980, 'A week before at 9:00']], 'All-day events')),
    card('Birthdays and anniversaries',
      h('label', { class: 'check' }, bdays, h('span', {}, 'Remind me in the browser on the day (from your contacts)')),
      h('label', { class: 'check' }, toPhone, h('span', {}, 'Offer phones a Birthdays calendar')),
      toPhone.checked ? [
        h('p', { class: 'hint' }, 'In DAVx5, open the account, refresh the list of calendars and tick Birthdays. It is read-only: change a date on the contact.'),
        h('label', { class: 'check' }, phoneAlarm, h('span', {}, 'Phones remind me on the day')),
        phoneAlarm.checked ? select('birthdayAhead', 0, [[0, 'No'], [1, '1 day before'], [2, '2 days before'], [3, '3 days before'], [7, 'A week before'], [14, 'Two weeks before']], 'And ahead of it') : null,
      ] : null,
      field('Reminder time', bdayTime)),
  ];
}

const PAGES = { account, appearance, security, sync, dashboards, contacts, books, calendar, notifications, invitations, subscriptions, feeds, people, backups, server };

