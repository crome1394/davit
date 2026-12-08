// The contact editor, for new and existing contacts.
//
// The form edits a copy of the contact as the server described it. Entries
// keep their `ref`, which tells the server which stored property each one
// came from, so saving touches only what was changed here.

import { api, get, post, put } from './api.js';
import { h, add, clear, icon, iconButton, button, menu, showError, avatar, dialog, confirmDialog, capital, MONTHS, toast } from './dom.js';
import { state, go, back, bookPath, loadContacts, emptyState } from './app.js';

let dirtyCheck = () => false;
export const editorIsDirty = () => dirtyCheck();

window.addEventListener('beforeunload', (ev) => {
  if (dirtyCheck()) ev.preventDefault();
});

// A picture pasted anywhere on the editor becomes the contact's photo.
let onPaste = null;
document.addEventListener('paste', (ev) => { if (onPaste) onPaste(ev); });

/** The first picture in a paste or a drop, if there is one. */
function pictureIn(data) {
  if (!data) return null;
  const item = [...data.items].find((i) => i.kind === 'file' && i.type.startsWith('image/'));
  return item ? item.getAsFile() : null;
}

export const TYPES = {
  emails: [['', 'No label'], ['home', 'Home'], ['work', 'Work'], ['other', 'Other']],
  phones: [['mobile', 'Mobile'], ['home', 'Home'], ['work', 'Work'], ['main', 'Main'], ['work fax', 'Work fax'], ['home fax', 'Home fax'], ['pager', 'Pager'], ['other', 'Other'], ['', 'No label']],
  addresses: [['home', 'Home'], ['work', 'Work'], ['other', 'Other'], ['', 'No label']],
  urls: [['', 'No label'], ['home', 'Home'], ['work', 'Work'], ['other', 'Other']],
  dates: [['birthday', 'Birthday'], ['anniversary', 'Anniversary']],
  related: ['spouse', 'partner', 'child', 'parent', 'mother', 'father', 'sibling', 'brother', 'sister', 'friend', 'relative', 'manager', 'assistant'].map((t) => [t, capital(t)]),
  ims: [['xmpp', 'XMPP'], ['matrix', 'Matrix'], ['signal', 'Signal'], ['telegram', 'Telegram'], ['whatsapp', 'WhatsApp'], ['sip', 'SIP'], ['skype', 'Skype'], ['irc', 'IRC'], ['x-other', 'Other']],
};

const BLANK = {
  prefix: '', given: '', middle: '', family: '', suffix: '', fullName: '', nickname: '', phoneticGiven: '', phoneticFamily: '',
  company: '', department: '', title: '', emails: [], phones: [], addresses: [], urls: [], ims: [], dates: [], related: [], custom: [],
  notes: '', labels: [], starred: false,
};

export function input(obj, key, label, opts = {}) {
  const el = h('input', {
    class: 'input', value: obj[key] || '', placeholder: label, 'aria-label': label, autocomplete: 'off',
    type: opts.type || 'text', inputMode: opts.inputMode, spellcheck: opts.spellcheck ?? false,
    oninput: () => { obj[key] = el.value; },
  });
  return el;
}

/** The label chooser beside an entry: a list of kinds, or free text. */
export function typePicker(item, options, allowCustom = true) {
  const known = options.some(([v]) => v === item.type);
  const opts = [...options];
  if (!known && item.type && item.type !== 'custom') opts.push([item.type, capital(item.type)]);
  if (allowCustom) opts.push(['custom', 'Custom…']);
  const custom = h('input', {
    class: 'input custom-label', value: item.label || '', placeholder: 'Label', 'aria-label': 'Custom label',
    hidden: item.type !== 'custom', oninput: () => { item.label = custom.value; },
  });
  const select = h('select', {
    class: 'input type', 'aria-label': 'Label',
    onchange: () => {
      item.type = select.value;
      custom.hidden = item.type !== 'custom';
      if (!custom.hidden) custom.focus(); else item.label = '';
    },
  }, opts.map(([v, text]) => h('option', { value: v, selected: v === item.type }, text)));
  return [select, custom];
}

export function dateInput(item) {
  const m = /^(\d{4}|-)-(\d{2})-(\d{2})$/.exec(item.value || '');
  if (item.value && !m) {
    // Written by another app in a form Davit does not take apart.
    return input(item, 'value', 'Date');
  }
  const part = { y: m && m[1] !== '-' ? m[1] : '', m: m ? Number(m[2]) : 0, d: m ? Number(m[3]) : '' };
  const sync = () => {
    part.y = year.value.trim();
    part.m = Number(month.value);
    part.d = Number(day.value);
    const valid = part.m >= 1 && part.m <= 12 && part.d >= 1 && part.d <= 31 && (!part.y || /^\d{4}$/.test(part.y));
    item.value = valid ? `${part.y || '-'}-${String(part.m).padStart(2, '0')}-${String(part.d).padStart(2, '0')}` : '';
  };
  const month = h('select', { class: 'input', 'aria-label': 'Month', onchange: sync },
    h('option', { value: 0 }, 'Month'), MONTHS.map((name, i) => h('option', { value: i + 1, selected: part.m === i + 1 }, name)));
  const day = h('input', { class: 'input short', type: 'number', min: 1, max: 31, placeholder: 'Day', 'aria-label': 'Day', value: part.d, oninput: sync });
  const year = h('input', { class: 'input short', inputMode: 'numeric', maxLength: 4, placeholder: 'Year (optional)', 'aria-label': 'Year, optional', value: part.y, oninput: sync });
  return h('div', { class: 'date-parts' }, month, day, year);
}

export function addressInputs(a) {
  return h('div', { class: 'addr' },
    input(a, 'street', 'Street address'), input(a, 'ext', 'Apartment, suite, etc.'),
    h('div', { class: 'pair' }, input(a, 'city', 'City'), input(a, 'region', 'State or province')),
    h('div', { class: 'pair' }, input(a, 'postcode', 'Postal code'), input(a, 'country', 'Country')),
    input(a, 'pobox', 'PO box'));
}

/** A repeatable group of entries: emails, phones, … */
function section(model, key, iconName, addLabel, makeRow, blank) {
  const rows = h('div', { class: 'rows' });
  const render = () => {
    clear(rows);
    model[key].forEach((item, i) => {
      add(rows, h('div', { class: 'entry' + (key === 'addresses' ? ' tall' : '') }, makeRow(item),
        iconButton('x', 'Remove', () => { model[key].splice(i, 1); render(); }, 'remove')));
    });
  };
  render();
  const adder = button(addLabel, () => {
    model[key].push(blank());
    render();
    const fields = rows.lastElementChild.querySelectorAll('input:not([hidden]), textarea');
    if (fields.length) fields[fields.length > 1 && key !== 'addresses' && key !== 'dates' ? fields.length - 1 : 0].focus();
  }, { kind: 'text', icon: 'plus' });
  return h('div', { class: 'form-section' }, icon(iconName, 'section-icon'), h('div', { class: 'section-body' }, rows, adder));
}

async function squareJpeg(file) {
  const bitmap = await createImageBitmap(file);
  const side = Math.min(bitmap.width, bitmap.height);
  const out = Math.min(side, 720);
  const canvas = h('canvas', { width: out, height: out });
  canvas.getContext('2d').drawImage(bitmap, (bitmap.width - side) / 2, (bitmap.height - side) / 2, side, side, 0, 0, out, out);
  return new Promise((resolve, reject) => canvas.toBlob((b) => (b ? resolve(b) : reject(new Error('Could not read that picture.'))), 'image/jpeg', 0.9));
}

export async function showEditor(main, id) {
  dirtyCheck = () => false;
  let data = null;
  if (id) {
    add(clear(main), h('p', { class: 'loading' }, 'Loading…'));
    try {
      data = await get(`/contacts/${id}`);
    } catch (e) {
      add(clear(main), emptyState('user', 'Contact not found', e.message, button('Back to contacts', () => go('#/'), { kind: 'primary' })));
      return;
    }
  }
  const model = structuredClone(data ? data.contact : BLANK);
  delete model.other;
  delete model.hasPhoto;
  if (!id) {
    model.emails.push({ type: '', label: '', value: '' });
    model.phones.push({ type: 'mobile', label: '', value: '' });
    // Created from a label's page: start with that label.
    const m = /^#\/label\/(.+)$/.exec(sessionStorage.getItem('davit.from') || '');
    if (m) model.labels.push(decodeURIComponent(m[1]));
  }
  const initial = JSON.stringify(model);
  let photo = null;        // a new picture, as a Blob
  let removePhoto = false;
  let saved = false;
  dirtyCheck = () => !saved && (JSON.stringify(model) !== initial || photo !== null || removePhoto);
  document.title = `${id ? 'Edit contact' : 'New contact'} · Davit`;

  // ---- photo
  const hasPhoto = () => (photo || (data && data.contact.hasPhoto && !removePhoto));
  const photoBox = h('div', { class: 'photo-edit' });
  const usePicture = async (blob) => {
    try {
      photo = await squareJpeg(blob);
      removePhoto = false;
      drawPhoto();
    } catch { showError(new Error('That file is not a picture Davit can read.')); }
  };
  const file = h('input', {
    type: 'file', accept: 'image/*', hidden: true,
    onchange: async () => {
      if (file.files[0]) await usePicture(file.files[0]);
      file.value = '';
    },
  });
  // Text pasted into a field stays text; any other paste with a picture in
  // it sets the photo.
  onPaste = (ev) => {
    if (!main.contains(photoBox)) { onPaste = null; return; }
    const pic = pictureIn(ev.clipboardData);
    if (!pic) return;
    const t = ev.target;
    const inField = t instanceof HTMLElement && (t.tagName === 'TEXTAREA' || (t.tagName === 'INPUT' && t.type !== 'file'));
    if (inField && ev.clipboardData.types.includes('text/plain')) return;
    ev.preventDefault();
    usePicture(pic);
  };
  photoBox.addEventListener('dragover', (ev) => {
    if ([...ev.dataTransfer.items].some((i) => i.kind === 'file')) { ev.preventDefault(); photoBox.classList.add('drop'); }
  });
  photoBox.addEventListener('dragleave', () => photoBox.classList.remove('drop'));
  photoBox.addEventListener('drop', (ev) => {
    photoBox.classList.remove('drop');
    const pic = pictureIn(ev.dataTransfer);
    if (!pic) return;
    ev.preventDefault();
    usePicture(pic);
  });
  function drawPhoto() {
    const name = [model.given, model.family].filter(Boolean).join(' ') || model.company || '?';
    const pic = photo
      ? h('span', { class: 'avatar huge' }, h('img', { src: URL.createObjectURL(photo), alt: '' }))
      : avatar({ id, name, etag: data ? data.etag : '', hasPhoto: hasPhoto() }, 'huge');
    add(clear(photoBox), 
      h('button', { type: 'button', class: 'photo-btn', title: `${hasPhoto() ? 'Change photo' : 'Add photo'} (or paste or drop a picture)`, onclick: () => file.click() }, pic, h('span', { class: 'photo-hint' }, icon(hasPhoto() ? 'edit' : 'plus'))),
      hasPhoto() ? button('Remove photo', () => { photo = null; removePhoto = true; drawPhoto(); }, { kind: 'text' }) : h('span', { class: 'hint photo-paste' }, 'Paste or drop a picture'), file);
  }
  drawPhoto();

  // ---- name and work
  const extraNames = ['prefix', 'middle', 'suffix', 'nickname', 'phoneticGiven', 'phoneticFamily'];
  const moreNames = h('div', { class: 'more-names', hidden: !extraNames.some((k) => model[k]) },
    h('div', { class: 'pair' }, input(model, 'prefix', 'Prefix'), input(model, 'middle', 'Middle name')),
    h('div', { class: 'pair' }, input(model, 'suffix', 'Suffix'), input(model, 'nickname', 'Nickname')),
    h('div', { class: 'pair' }, input(model, 'phoneticGiven', 'Phonetic first name'), input(model, 'phoneticFamily', 'Phonetic last name')));
  const first = input(model, 'given', 'First name');
  const toggleNames = iconButton('down', 'More name fields', () => {
    moreNames.hidden = !moreNames.hidden;
    toggleNames.classList.toggle('open', !moreNames.hidden);
  }, 'expander' + (moreNames.hidden ? '' : ' open'));
  const names = h('div', { class: 'form-section' }, icon('user', 'section-icon'),
    h('div', { class: 'section-body' }, h('div', { class: 'entry' }, h('div', { class: 'pair grow' }, first, input(model, 'family', 'Last name')), toggleNames), moreNames));
  const work = h('div', { class: 'form-section' }, icon('building', 'section-icon'),
    h('div', { class: 'section-body' }, h('div', { class: 'pair' }, input(model, 'company', 'Company'), input(model, 'title', 'Job title')), input(model, 'department', 'Department')));

  // ---- labels
  const labelBox = h('div', { class: 'chips' });
  function drawLabels() {
    add(clear(labelBox), 
      model.labels.map((l, i) => h('span', { class: 'chip' }, l, iconButton('x', `Remove ${l}`, () => { model.labels.splice(i, 1); drawLabels(); }))),
      h('button', {
        class: 'chip add', type: 'button',
        onclick: (ev) => {
          const taken = (l) => model.labels.some((x) => x.toLowerCase() === l.toLowerCase());
          const field = h('input', { class: 'input', placeholder: 'New label', 'aria-label': 'New label' });
          const addNew = () => { const v = field.value.trim(); if (v && !taken(v)) model.labels.push(v); drawLabels(); };
          const m = menu(ev.currentTarget, [
            ...state.labels.filter((l) => !taken(l)).map((l) => ({ label: l, icon: 'label', run: () => { model.labels.push(l); drawLabels(); } })),
            { node: h('form', { class: 'menu-form', onsubmit: (e) => { e.preventDefault(); m.remove(); addNew(); } }, field, button('Add', null, { type: 'submit', kind: 'text' })) },
          ]);
        },
      }, icon('label'), 'Add label'));
  }
  drawLabels();

  const simple = (options, placeholder, opts) => (item) => [typePicker(item, options), input(item, 'value', placeholder, opts)];
  const notes = h('textarea', { class: 'input', rows: 4, placeholder: 'Notes', 'aria-label': 'Notes', value: model.notes, oninput: () => { model.notes = notes.value; } });

  const form = h('form', { class: 'editor', onsubmit: (ev) => { ev.preventDefault(); save(); } },
    h('div', { class: 'editor-top' }, photoBox, labelBox),
    names, work,
    section(model, 'emails', 'mail', 'Add email', simple(TYPES.emails, 'Email', { type: 'email', inputMode: 'email' }), () => ({ type: '', label: '', value: '' })),
    section(model, 'phones', 'phone', 'Add phone', simple(TYPES.phones, 'Phone', { type: 'tel', inputMode: 'tel' }), () => ({ type: 'mobile', label: '', value: '' })),
    section(model, 'addresses', 'pin', 'Add address', (a) => [typePicker(a, TYPES.addresses), addressInputs(a)],
      () => ({ type: 'home', label: '', street: '', ext: '', pobox: '', city: '', region: '', postcode: '', country: '' })),
    section(model, 'dates', 'calendar', 'Add birthday or date', (d) => [typePicker(d, TYPES.dates), dateInput(d)],
      () => ({ type: model.dates.some((d) => d.type === 'birthday') ? 'anniversary' : 'birthday', label: '', value: '' })),
    section(model, 'urls', 'link', 'Add website', simple(TYPES.urls, 'Website', { inputMode: 'url' }), () => ({ type: '', label: '', value: '' })),
    section(model, 'related', 'heart', 'Add related person', simple(TYPES.related, 'Name'), () => ({ type: 'spouse', label: '', value: '' })),
    section(model, 'ims', 'chat', 'Add chat address', (m) => [typePicker(m, TYPES.ims, false), input(m, 'value', 'Address or user name')], () => ({ type: 'xmpp', label: '', value: '' })),
    section(model, 'custom', 'tool', 'Add custom field', (f) => [input(f, 'label', 'Field name'), input(f, 'value', 'Value')], () => ({ type: '', label: '', value: '' })),
    h('div', { class: 'form-section' }, icon('note', 'section-icon'), h('div', { class: 'section-body' }, notes)),
    h('button', { type: 'submit', hidden: true }));

  const saveBtn = button('Save', () => save(), { kind: 'primary' });
  // Leaving goes Back to where the editor was opened from (the contact,
  // or the list at the same row), so Back there does not return here.
  const leave = async () => {
    if (dirtyCheck() && !await confirmDialog('Discard changes?', 'This contact has changes that are not saved.', 'Discard', { danger: true })) return;
    saved = true;
    back(id ? `#/c/${id}` : '#/');
  };
  const head = h('div', { class: 'detail-head sticky' },
    iconButton('x', 'Cancel', leave), h('h1', {}, id ? 'Edit contact' : 'New contact'), h('span', { class: 'grow' }), saveBtn);

  async function save() {
    for (const f of model.custom) if (f.value.trim() && !f.label.trim()) return showError(new Error('Give each custom field a name.'));
    const bad = form.querySelector('input[type=email]:invalid');
    if (bad) { bad.focus(); return showError(new Error('That email address does not look right.')); }
    saveBtn.disabled = true;
    try {
      let res = id
        ? await put(`/contacts/${id}`, { etag: data.etag, contact: model })
        : await post(`${bookPath()}/contacts`, { contact: model });
      if (photo) res = await api('PUT', `/contacts/${res.id}/photo?etag=${res.etag}`, photo, { raw: true });
      else if (removePhoto) res = await api('DELETE', `/contacts/${res.id}/photo?etag=${res.etag}`);
      saved = true;
      await loadContacts();
      toast(id ? 'Saved.' : 'Contact created.', { ms: 2500 });
      if (id) back(`#/c/${id}`);
      else go(`#/c/${res.id}`, { replace: true });
    } catch (e) {
      if (e.data && e.data.conflict) {
        dialog({
          title: 'This contact changed elsewhere',
          body: h('p', {}, 'A phone or another browser changed this contact while you were editing, so saving now would undo that change. Load the current version to continue; your edits here are not saved.'),
          actions: [{ label: 'Keep editing' }, { label: 'Load current version', kind: 'primary', run: () => { saved = true; showEditor(main, id); } }],
        });
      } else {
        showError(e);
      }
    } finally {
      saveBtn.disabled = false;
    }
  }

  form.addEventListener('keydown', (ev) => {
    if ((ev.ctrlKey || ev.metaKey) && (ev.key === 'Enter' || ev.key === 's')) { ev.preventDefault(); save(); }
  });
  main.className = 'main page';
  add(clear(main), head, form);
  main.scrollTop = 0;
  if (!id) first.focus();
}
