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
  let groups;
  try {
    if (!state.loaded) await loadContacts();
    groups = (await get(`${bookPath()}/duplicates`)).groups;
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
        if (!r.failedCount) { go('#/'); toast(`${r.created + r.updated} contacts imported.`); return true; }
        return false;
      },
    }],
  });
}
