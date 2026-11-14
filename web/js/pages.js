// Merge and fix, the trash, and the import dialog.

import { api, get, post } from './api.js';
import { h, add, clear, button, iconButton, icon, showError, avatar, when, dialog, toast, confirmDialog } from './dom.js';
import { state, go, bookPath, loadContacts, emptyState } from './app.js';

// ---------------------------------------------------------------- merge

const dismissedKey = () => `davit.dismissed.${state.bookId}`;
const groupKey = (ids) => [...ids].sort((a, b) => a - b).join(',');

export async function showMerge(main) {
  document.title = 'Merge and fix · Davit';
  main.className = 'main page';
  add(clear(main), h('p', { class: 'loading' }, 'Looking for duplicates…'));
  let groups, linked, newFormat, junk;
  try {
    if (!state.loaded) await loadContacts();
    groups = (await get(`${bookPath()}/duplicates`)).groups;
    linked = (await get(`${bookPath()}/photo-links`)).count;
    newFormat = (await get(`${bookPath()}/vcard4`)).count;
    junk = await get(`${bookPath()}/junk`);
  } catch (e) { return showError(e); }
  const dismissed = new Set(JSON.parse(localStorage.getItem(dismissedKey()) || '[]'));
  groups = groups.filter((g) => !dismissed.has(groupKey(g)));
  const byId = new Map(state.contacts.map((c) => [c.id, c]));
  const mergeOne = async (ids) => { await post(`${bookPath()}/merge`, { ids }); };
  const again = async () => { await loadContacts(); showMerge(main); };

  const head = h('div', { class: 'list-head' }, h('h1', {}, 'Merge and fix'), h('span', { class: 'grow' }),
    groups.length > 1 ? button(`Merge all (${groups.length})`, async () => {
      if (!await confirmDialog('Merge all', `Merge all ${groups.length} sets of duplicates? Every detail is kept; the extra copies go to the trash.`, 'Merge all')) return;
      try { for (const g of groups) await mergeOne(g); toast('Duplicates merged.'); } catch (e) { showError(e); }
      again();
    }, { kind: 'primary', icon: 'merge' }) : null);
  add(clear(main), head);
  if (linked) add(main, photoLinksCard(linked, again));
  if (newFormat) add(main, formatCard(newFormat, again));
  if (junk.count) add(main, junkCard(junk, again));
  if (!groups.length) {
    add(main, emptyState('check', 'No duplicates found', 'Contacts with the same name, or with similar names and a shared email address or phone number, are listed here so you can merge them.'));
    return;
  }
  add(main, h('p', { class: 'hint lead' }, 'These look like the same person entered twice: the same name, or similar names with a shared email address or phone number. Check each before merging. Merging keeps every detail from each; the first one listed keeps its name and photo.'));
  for (const g of groups) {
    const people = g.map((id) => byId.get(id)).filter(Boolean);
    if (people.length < 2) continue;
    add(main, h('section', { class: 'card dupe' },
      h('div', { class: 'dupe-people' }, people.map((c) => h('a', { class: 'dupe-person', href: `#/c/${c.id}` }, avatar(c),
        h('div', {}, h('strong', {}, c.name), h('span', {}, [...c.emails, ...c.phones].slice(0, 3).join(' · ') || 'No email or phone'))))),
      h('div', { class: 'dupe-acts' },
        button('Dismiss', () => {
          dismissed.add(groupKey(g));
          localStorage.setItem(dismissedKey(), JSON.stringify([...dismissed]));
          showMerge(main);
        }, { kind: 'text' }),
        button('Merge', async () => { try { await mergeOne(g); toast('Contacts merged.'); } catch (e) { showError(e); } again(); }, { icon: 'merge' }))));
  }
}

// A Google export gives most photos as a link to Google's servers instead
// of the picture. This downloads them into the contacts, a few per request
// so progress can be shown.
function photoLinksCard(count, again) {
  const status = h('p', {}, 'An export from Google stores most photos this way. Phones fetch the link, but the pictures still live with Google and vanish if the link does. Downloading saves each picture inside its contact; phones pick up the change on their next sync.');
  const failures = h('ul', { hidden: true });
  const start = button('Download photos', async () => {
    start.disabled = true;
    let after = 0, saved = 0;
    const failed = [];
    try {
      while (after !== null) {
        status.textContent = `Downloading… ${saved + failed.length} of ${count}`;
        const r = await post(`${bookPath()}/photo-links/fetch`, { after });
        saved += r.saved;
        failed.push(...r.failed);
        after = r.next;
      }
    } catch (e) { showError(e); }
    toast(`${saved} photo${saved === 1 ? '' : 's'} saved${failed.length ? `, ${failed.length} could not be downloaded` : ''}.`);
    if (!failed.length) return again();
    await loadContacts();
    status.textContent = `${saved} saved. These could not be downloaded; open one to add a photo by hand:`;
    add(clear(failures), failed.map((f) => h('li', {}, h('a', { href: `#/c/${f.id}` }, f.name || '(No name)'), ` — ${f.reason}`)));
    failures.hidden = false;
    start.disabled = false;
    start.textContent = 'Try again';
  }, { kind: 'primary', icon: 'download' });
  return h('section', { class: 'card fix-photos' },
    h('div', {}, h('strong', {}, `${count} contact${count === 1 ? ' has a photo that is' : 's have photos that are'} only a web link`), status, failures),
    start);
}

// Contacts a phone saved in the newer vCard 4.0 format, which Apple devices
// cannot read. Converting rewrites only what the two formats write
// differently; the earlier version stays in each contact's history.
function formatCard(count, again) {
  const start = button('Convert', async () => {
    start.disabled = true;
    try {
      const r = await post(`${bookPath()}/vcard4`, {});
      toast(`${r.converted} contact${r.converted === 1 ? '' : 's'} converted.`);
    } catch (e) { showError(e); }
    again();
  }, { kind: 'primary', icon: 'sync' });
  return h('section', { class: 'card fix-photos' },
    h('div', {}, h('strong', {}, `${count} contact${count === 1 ? ' is' : 's are'} stored in the newer vCard 4.0 format`),
      h('p', {}, 'Apple devices only read the older 3.0 format, which every other app reads too. Converting changes how a few details are written (photo, dates), not the details themselves, and each contact\'s History keeps the version from before. Phones pick up the change on their next sync.')),
    start);
}

// Contacts holding characters that show nothing: control codes from old
// software, stray zero-width spaces. They can make search miss a contact
// or an app show a box where nothing should be.
function junkCard(junk, again) {
  const start = button('Clean up', async () => {
    start.disabled = true;
    try {
      const r = await post(`${bookPath()}/junk`, {});
      toast(`${r.cleaned} contact${r.cleaned === 1 ? '' : 's'} cleaned.`);
    } catch (e) { showError(e); }
    again();
  }, { kind: 'primary', icon: 'check' });
  const more = junk.count - junk.names.length;
  return h('section', { class: 'card fix-photos' },
    h('div', {}, h('strong', {}, `${junk.count} contact${junk.count === 1 ? ' has' : 's have'} invisible junk characters`),
      h('p', {}, 'Control codes and zero-width spaces, usually left by old software or a copy-and-paste. They show nothing but can stop a search finding the contact. Cleaning up changes nothing you can see; each contact\'s History keeps the version from before.'),
      h('p', {}, `In: ${junk.names.map((n) => n || '(No name)').join(', ')}${more > 0 ? ` and ${more} more` : ''}.`)),
    start);
}

// ---------------------------------------------------------------- trash

export async function showTrash(main) {
  document.title = 'Trash · Davit';
  main.className = 'main page';
  let items;
  try {
    items = (await get(`${bookPath()}/trash`)).items;
  } catch (e) { return showError(e); }
  const picked = new Set();
  const again = async () => { await loadContacts(); showTrash(main); };
  const act = async (path, body, message) => {
    try { await post(`${bookPath()}/trash/${path}`, body); toast(message); } catch (e) { showError(e); }
    again();
  };
  const days = state.session.trashDays;
  const bar = h('div', { class: 'list-head' });
  const drawBar = () => {
    add(clear(bar), h('h1', {}, 'Trash', h('span', { class: 'count' }, ` (${items.length})`)), h('span', { class: 'grow' }),
      picked.size ? [
        button(`Restore ${picked.size}`, () => act('restore', { ids: [...picked] }, 'Restored.'), { kind: 'primary' }),
        button('Delete forever', async () => {
          if (await confirmDialog('Delete forever', `Delete ${picked.size} contact${picked.size === 1 ? '' : 's'} for good? This cannot be undone.`, 'Delete forever', { danger: true })) act('purge', { ids: [...picked] }, 'Deleted.');
        }, { kind: 'danger' }),
      ] : items.length ? button('Empty trash', async () => {
        if (await confirmDialog('Empty trash', `Delete all ${items.length} contacts in the trash for good? This cannot be undone.`, 'Empty trash', { danger: true })) act('purge', { all: true }, 'Trash emptied.');
      }, { kind: 'text' }) : null);
  };
  drawBar();
  add(clear(main), bar);
  if (!items.length) {
    add(main, emptyState('trash', 'Trash is empty', days > 0 ? `Deleted contacts wait here for ${days} days, whether you deleted them here or on a phone.` : 'Deleted contacts wait here until you remove them.'));
    return;
  }
  add(main, h('p', { class: 'hint lead' }, days > 0 ? `Contacts in the trash are deleted for good after ${days} days. A restored contact returns to your phone on its next sync.` : 'Contacts stay in the trash until you delete them.'));
  const list = h('div', { class: 'list' });
  for (const t of items) {
    const box = h('input', { type: 'checkbox', 'aria-label': `Select ${t.name}`, onchange: () => { if (box.checked) picked.add(t.id); else picked.delete(t.id); drawBar(); } });
    add(list, h('label', { class: 'row trash-row' },
      h('div', { class: 'cell name' }, box, avatar({ name: t.name }), h('span', { class: 'name-text' }, t.name || '(No name)', t.group ? ' (label)' : '')),
      h('div', { class: 'cell email' }, [...t.emails, ...t.phones][0] || ''),
      h('div', { class: 'cell job' }, `Deleted ${when(t.deleted)}`),
      h('div', { class: 'cell labels' }, t.source ? `by ${t.source}` : ''),
      h('div', { class: 'cell acts' }, iconButton('sync', 'Restore', (ev) => { ev.preventDefault(); act('restore', { ids: [t.id] }, 'Restored.'); }))));
  }
  add(main, list);
}

// --------------------------------------------------------------- import

export function importDialog() {
  const today = new Date().toISOString().slice(0, 10);
  const file = h('input', { type: 'file', accept: '.vcf,.vcard,text/vcard,text/x-vcard', class: 'input' });
  const useLabel = h('input', { type: 'checkbox', checked: true });
  const label = h('input', { class: 'input', value: `Imported ${today}`, 'aria-label': 'Label for imported contacts' });
  const result = h('div', { class: 'import-result', hidden: true });
  dialog({
    title: 'Import contacts',
    body: [
      h('p', {}, 'Choose a vCard (.vcf) file. From Google Contacts: Export → vCard (for iOS Contacts).'),
      h('label', { class: 'field' }, h('span', {}, 'File'), file),
      h('label', { class: 'check' }, useLabel, h('span', {}, 'Label the imported contacts')), label,
      h('p', { class: 'hint' }, 'A contact that is already here (same ID) is updated, not duplicated. Afterwards, Merge and fix finds any look-alikes.'),
      result,
    ],
    actions: [{ label: 'Close' }, {
      label: 'Import', kind: 'primary',
      run: async () => {
        if (!file.files[0]) { toast('Choose a file first.'); return false; }
        const text = await file.files[0].text();
        const q = useLabel.checked && label.value.trim() ? `?label=${encodeURIComponent(label.value.trim())}` : '';
        const r = await api('POST', `${bookPath()}/import${q}`, text, { raw: true });
        await loadContacts();
        add(clear(result), 
          h('p', {}, icon('check'), ` ${r.created} added, ${r.updated} updated, ${r.unchanged} already up to date.`),
          r.failedCount ? h('div', { class: 'form-error' }, h('p', {}, `${r.failedCount} could not be read:`), h('ul', {}, r.failed.map((f) => h('li', {}, f)))) : null);
        result.hidden = false;
        file.value = '';
        if (!r.failedCount) {
          go('#/');
          let linked = 0;
          try { linked = (await get(`${bookPath()}/photo-links`)).count; } catch { /* the import itself went fine */ }
          if (linked) toast(`${r.created + r.updated} contacts imported. ${linked} have photos that are only web links.`, { action: { label: 'Fix', run: () => go('#/merge') }, ms: 15000 });
          else toast(`${r.created + r.updated} contacts imported.`);
          return true;
        }
        return false;
      },
    }],
  });
}
