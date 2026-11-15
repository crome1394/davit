// The event editor: a page of its own, like a contact's editor. A new
// event, a whole event, or one occurrence of a repeating event.

import { get, post, put } from './api.js';
import { state as app, loadContacts } from './app.js';
import { h, add, clear, icon, iconButton, button, menu, closeMenu, toast, showError, confirmDialog, dialog } from './dom.js';
import { go } from './app.js';
import { TZ, cal, loadCalendars, colorOf, askScope, describeRepeat, calendarHome, parseDay, parseLocal, fmtLocal, ymd, addDays, reminderText, EVENT_COLORS, hexOf, prefs, defaultReminders } from './calendar.js';
import { themeOf, scene } from './themes.js';
import { refreshReminders } from './notify.js';

let initial = '';
let current = () => '';

export function calEditorIsDirty() {
  return initial !== '' && current() !== initial;
}

const WD = ['SU', 'MO', 'TU', 'WE', 'TH', 'FR', 'SA'];
const NTH = { 1: 'first', 2: 'second', 3: 'third', 4: 'fourth', '-1': 'last' };

// The choices Google-style calendars offer, worked out from the start date.
function repeatChoices(start) {
  const wd = WD[start.getDay()];
  const n = Math.ceil(start.getDate() / 7);
  const last = addDays(start, 7).getMonth() !== start.getMonth();
  const dayLong = start.toLocaleDateString(undefined, { weekday: 'long' });
  const out = [
    ['none', 'Does not repeat', null],
    ['daily', 'Daily', { freq: 'daily' }],
    ['weekly', `Weekly on ${dayLong}`, { freq: 'weekly', days: [] }],
    ['weekdays', 'Every weekday (Monday to Friday)', { freq: 'weekly', days: ['MO', 'TU', 'WE', 'TH', 'FR'] }],
    ['monthday', `Monthly on day ${start.getDate()}`, { freq: 'monthly', position: '' }],
  ];
  if (n <= 4) out.push(['monthnth', `Monthly on the ${NTH[n]} ${dayLong}`, { freq: 'monthly', position: `${n}${wd}` }]);
  if (last) out.push(['monthlast', `Monthly on the last ${dayLong}`, { freq: 'monthly', position: `-1${wd}` }]);
  out.push(['yearly', `Annually on ${start.toLocaleDateString(undefined, { month: 'long', day: 'numeric' })}`, { freq: 'yearly' }]);
  return out.map(([key, label, r]) => [key, label, r && { interval: 1, days: [], position: '', ends: 'never', count: 0, until: '', custom: false, rule: '', ...r }]);
}

function sameRule(a, b) {
  if (!a || !b) return !a && !b;
  const pick = (r) => JSON.stringify([r.freq, r.interval, [...(r.days || [])].sort(), r.position || '', r.ends, r.ends === 'count' ? r.count : 0, r.ends === 'until' ? r.until : '', !!r.custom]);
  return pick(a) === pick(b);
}

function zones() {
  try { return Intl.supportedValuesOf('timeZone'); } catch { return [TZ]; }
}

export async function showEventEditor(main, route) {
  main.className = 'main page cal-editor';
  add(clear(main), h('p', { class: 'loading' }, 'Loading…'));
  initial = '';
  try { if (!cal.calendars.length) await loadCalendars(); } catch (e) { return showError(e); }
  let data = null;
  let v;
  let calId;
  const at = route.at ? decodeURIComponent(route.at) : '';
  if (route.id) {
    try { data = await get(`/events/${route.id}?tz=${encodeURIComponent(TZ)}${at ? `&at=${encodeURIComponent(at)}` : ''}`); } catch (e) {
      add(clear(main), h('p', { class: 'form-error' }, e.message));
      return;
    }
    v = data.event;
    calId = data.calId;
  } else {
    const draft = JSON.parse(sessionStorage.getItem('davit.cal.draft') || 'null');
    sessionStorage.removeItem('davit.cal.draft');
    const now = new Date();
    const start = new Date(now.getFullYear(), now.getMonth(), now.getDate(), now.getHours() + 1);
    v = draft || { title: '', allDay: false, start: fmtLocal(start), end: fmtLocal(new Date(start.getTime() + prefs.length() * 60000)), timezone: TZ, reminders: defaultReminders(false), busy: true, status: 'confirmed' };
    v = { location: '', description: '', url: '', repeat: null, color: '', guests: [], organizer: '', ...v };
    calId = (draft && draft.calId) || (cal.calendars.find((c) => !cal.hidden.has(c.id)) || cal.calendars[0]).id;
  }
  const original = JSON.parse(JSON.stringify(v));
  document.title = `${route.id ? 'Edit event' : 'New event'} · Davit`;

  // ---- fields
  const titleIn = h('input', { class: 'input ev-title', value: v.title, placeholder: 'Add title', 'aria-label': 'Title' });
  const allDay = h('input', { type: 'checkbox', checked: v.allDay });
  const sDate = h('input', { type: 'date', class: 'input', value: v.start.slice(0, 10), 'aria-label': 'Start date' });
  const sTime = h('input', { type: 'time', class: 'input', step: 300, value: v.allDay ? '09:00' : v.start.slice(11, 16), 'aria-label': 'Start time' });
  const eTime = h('input', { type: 'time', class: 'input', step: 300, value: v.allDay ? '10:00' : v.end.slice(11, 16), 'aria-label': 'End time' });
  const eDate = h('input', { type: 'date', class: 'input', value: v.end.slice(0, 10), 'aria-label': 'End date' });
  const zone = h('select', { class: 'input zone', 'aria-label': 'Time zone' });
  const zoneList = zones();
  if (!zoneList.includes(v.timezone)) zoneList.unshift(v.timezone);
  add(zone, zoneList.map((z) => h('option', { value: z, selected: z === (v.timezone || TZ) }, z.replace(/_/g, ' '))));
  const zoneRow = h('label', { class: 'field zone-row', hidden: (v.timezone || TZ) === TZ }, h('span', {}, 'Time zone'), zone);

  const repeat = h('select', { class: 'input', 'aria-label': 'Repeat' });
  const custom = h('div', { class: 'custom-repeat', hidden: true });
  let rule = v.repeat ? { ...v.repeat } : null;
  const cEvery = h('input', { type: 'number', class: 'input num', min: 1, max: 999, value: (rule && rule.interval) || 1 });
  const cFreq = h('select', { class: 'input' }, [['daily', 'day'], ['weekly', 'week'], ['monthly', 'month'], ['yearly', 'year']].map(([f, l]) => h('option', { value: f }, l)));
  const cDays = h('div', { class: 'day-toggles' }, ['SU', 'MO', 'TU', 'WE', 'TH', 'FR', 'SA'].map((d, i) => h('button', { type: 'button', class: 'day-toggle', 'data-day': d, 'aria-pressed': 'false' }, new Date(2026, 1, 1 + i).toLocaleDateString(undefined, { weekday: 'narrow' }))));
  const cEnds = h('select', { class: 'input' }, [['never', 'Never'], ['until', 'On'], ['count', 'After']].map(([k, l]) => h('option', { value: k }, l)));
  const cUntil = h('input', { type: 'date', class: 'input' });
  const cCount = h('input', { type: 'number', class: 'input num', min: 1, max: 9999, value: 10 });
  add(custom, h('div', { class: 'row' }, h('span', {}, 'Repeat every'), cEvery, cFreq), h('div', { class: 'row days-row' }, h('span', {}, 'On'), cDays),
    h('div', { class: 'row' }, h('span', {}, 'Ends'), cEnds, cUntil, cCount, h('span', { class: 'count-label' }, 'times')));
  cDays.addEventListener('click', (ev) => {
    const b = ev.target.closest('.day-toggle');
    if (b) b.setAttribute('aria-pressed', String(b.getAttribute('aria-pressed') !== 'true'));
  });

  const startDate = () => parseDay(sDate.value || ymd(new Date()));
  const fillRepeat = () => {
    const choices = repeatChoices(startDate());
    let chosen = 'none';
    if (rule) chosen = (choices.find(([, , r]) => sameRule(r, { ...rule, ends: 'never', count: 0, until: '' }) && rule.ends === 'never') || ['custom'])[0];
    add(clear(repeat), choices.map(([k, l]) => h('option', { value: k }, l)),
      rule && rule.custom ? h('option', { value: 'kept' }, `Custom rule (kept as it is)`) : null,
      h('option', { value: 'custom' }, rule && !rule.custom && chosen === 'custom' ? `Custom: ${describeRepeat(rule, startDate())}` : 'Custom…'));
    repeat.value = rule && rule.custom ? 'kept' : chosen;
  };
  const showCustom = () => {
    const r = rule && !rule.custom ? rule : { freq: 'weekly', interval: 1, days: [WD[startDate().getDay()]], ends: 'never' };
    cEvery.value = r.interval || 1;
    cFreq.value = r.freq;
    cDays.querySelectorAll('.day-toggle').forEach((b) => b.setAttribute('aria-pressed', String((r.days && r.days.length ? r.days : [WD[startDate().getDay()]]).includes(b.dataset.day))));
    cEnds.value = r.ends || 'never';
    cUntil.value = r.until || ymd(addDays(startDate(), 90));
    cCount.value = r.count || 10;
    custom.hidden = false;
    syncCustom();
  };
  const syncCustom = () => {
    cDays.closest('.row').hidden = cFreq.value !== 'weekly';
    cUntil.hidden = cEnds.value !== 'until';
    cCount.hidden = cEnds.value !== 'count';
    custom.querySelector('.count-label').hidden = cEnds.value !== 'count';
  };
  cFreq.onchange = syncCustom;
  cEnds.onchange = syncCustom;
  repeat.onchange = () => {
    custom.hidden = true;
    if (repeat.value === 'custom') { showCustom(); return; }
    if (repeat.value === 'kept') { rule = { ...v.repeat }; return; }
    const found = repeatChoices(startDate()).find(([k]) => k === repeat.value);
    rule = found ? found[2] : null;
  };
  const readRule = () => {
    if (repeat.value === 'kept') return v.repeat;
    if (repeat.value !== 'custom') {
      const found = repeatChoices(startDate()).find(([k]) => k === repeat.value);
      if (!found || !found[2]) return null;
      // A rule chosen from the list keeps the event's own ending.
      const keepEnd = rule && !rule.custom ? { ends: rule.ends, count: rule.count, until: rule.until } : {};
      return { ...found[2], ...keepEnd };
    }
    if (custom.hidden) return rule;
    const days = [...cDays.querySelectorAll('.day-toggle[aria-pressed="true"]')].map((b) => b.dataset.day);
    return { freq: cFreq.value, interval: Math.max(1, Number(cEvery.value) || 1), days: cFreq.value === 'weekly' ? days : [], position: '', ends: cEnds.value, count: Number(cCount.value) || 1, until: cUntil.value, custom: false, rule: '' };
  };
  fillRepeat();

  const location = h('input', { class: 'input', value: v.location, placeholder: 'Add location', 'aria-label': 'Location' });
  const url = h('input', { class: 'input', type: 'url', value: v.url, placeholder: 'Add a web link', 'aria-label': 'Web link' });
  const description = h('textarea', { class: 'input', rows: 5, placeholder: 'Add description', 'aria-label': 'Description' });
  description.value = v.description;

  let reminders = [...v.reminders];
  const remBox = h('div', { class: 'reminders' });
  const REM = [[0, 'At the start'], [5, '5 minutes before'], [10, '10 minutes before'], [15, '15 minutes before'], [30, '30 minutes before'], [60, '1 hour before'], [120, '2 hours before'], [420, 'The day before at 17:00'], [900, 'The day before at 9:00'], [1440, '1 day before'], [2880, '2 days before'], [10080, '1 week before']];
  const drawRem = () => add(clear(remBox), reminders.map((m, i) => {
    const sel = h('select', { class: 'input', 'aria-label': 'Notification' }, (REM.some(([x]) => x === m) ? REM : [[m, reminderText(m)], ...REM]).map(([x, l]) => h('option', { value: x, selected: x === m }, l)));
    sel.onchange = () => { reminders[i] = Number(sel.value); };
    return h('div', { class: 'reminder' }, icon('bell'), sel, iconButton('x', 'Remove notification', () => { reminders.splice(i, 1); drawRem(); }));
  }), reminders.length < 5 ? button('Add notification', () => { reminders.push(30); drawRem(); }, { kind: 'text', icon: 'plus' }) : null);
  drawRem();

  const calPick = h('select', { class: 'input', 'aria-label': 'Calendar' }, cal.calendars.map((c) => h('option', { value: c.id, selected: c.id === calId }, c.name)));
  // The event's own colour, or (empty) its calendar's.
  let color = v.color || '';
  const dot = h('button', { type: 'button', class: 'cal-dot', title: 'Event colour', 'aria-label': 'Event colour', 'aria-haspopup': 'menu' });
  const calColor = () => colorOf(cal.calendars.find((c) => c.id === Number(calPick.value)));
  const paintDot = () => { dot.style.background = color && CSS.supports('color', color) ? hexOf(color) : calColor(); };
  dot.onclick = () => {
    const swatch = (hex) => { const sw = h('span', { class: 'menu-swatch' }); sw.style.background = hex; return sw; };
    const item = (value, label, hex) => ({ node: h('button', { type: 'button', role: 'menuitemradio', 'aria-checked': String(color === value), class: `menu-item${color === value ? ' on' : ''}`, onclick: () => { color = value; paintDot(); closeMenu(); } }, swatch(hex), h('span', {}, label), color === value ? icon('check', 'tick') : null) });
    menu(dot, [item('', 'Calendar colour', calColor()), '-', ...EVENT_COLORS.map(([name, label]) => item(name, label, hexOf(name)))]);
  };
  calPick.onchange = paintDot;
  paintDot();
  // ---- guests
  let guests = (v.guests || []).map((g) => ({ ...g }));
  const mail = await get('/mail').catch(() => ({ configured: false }));
  const myAddress = mail.settings ? mail.settings.address : '';
  const mine = mail.mine || [];
  const organising = !v.organizer || mine.includes(v.organizer) || !route.id;
  if (!app.loaded) { try { await loadContacts({ quiet: true }); } catch { /* no suggestions then */ } }
  // The address invitations go out from: it organises, so it is not a guest.
  // Any other address, the account's own included, can be invited.
  const organizerAddress = (v.organizer || myAddress || mine[0] || '').toLowerCase();
  const people = app.contacts.flatMap((c) => c.emails.map((e) => ({ name: c.name, email: e.toLowerCase() })));
  const guestIn = h('input', { class: 'input', type: 'text', placeholder: 'Add guests: a name or an email address', 'aria-label': 'Add guest', autocomplete: 'off', spellcheck: false });
  const suggest = h('div', { class: 'guest-suggest', role: 'listbox', hidden: true });
  let picks = [];
  let pickAt = -1;
  const drawSuggest = () => {
    const q = guestIn.value.split(/[,;]/).pop().trim().toLowerCase();
    picks = q ? people.filter((p) => (p.name.toLowerCase().includes(q) || p.email.includes(q)) && p.email !== organizerAddress && !guests.some((g) => g.email === p.email)).slice(0, 8) : [];
    pickAt = picks.length ? 0 : -1;
    add(clear(suggest), picks.map((p, n) => h('button', {
      type: 'button', role: 'option', class: `suggest-row${n === pickAt ? ' on' : ''}`, 'aria-selected': String(n === pickAt),
      onmousedown: (ev) => { ev.preventDefault(); choose(p); },
    }, h('span', {}, p.name || p.email), p.name ? h('span', { class: 'sub' }, p.email) : null)));
    suggest.hidden = !picks.length;
  };
  const choose = (p) => {
    const parts = guestIn.value.split(/[,;]/);
    parts[parts.length - 1] = p.email;
    guestIn.value = parts.join(', ');
    addGuest();
    guestIn.focus();
  };
  guestIn.addEventListener('input', drawSuggest);
  guestIn.addEventListener('blur', () => { setTimeout(() => { suggest.hidden = true; }, 150); });
  const guestList = h('div', { class: 'guest-list' });
  const STATUS = { accepted: ['check', 'Going'], declined: ['x', 'Not going'], tentative: ['clock', 'Maybe'], 'needs-action': ['mail', 'Invited'] };
  const organizerRow = () => {
    const contact = people.find((p) => p.email === organizerAddress);
    const name = organising ? (mail.settings && mail.settings.name) || app.session.user.displayName || organizerAddress : (contact && contact.name) || organizerAddress;
    return h('div', { class: 'guest s-accepted organizer' }, h('span', { class: 'guest-ic', title: 'Organiser' }, icon('user')),
      h('span', { class: 'guest-name' }, name, organising ? ' (you)' : '', organizerAddress && name !== organizerAddress ? h('span', { class: 'sub' }, ` ${organizerAddress}`) : null),
      h('span', { class: 'sub' }, 'Organiser'));
  };
  const drawGuests = () => add(clear(guestList), guests.length && organizerAddress ? organizerRow() : null, guests.map((g, i) => {
    const contact = app.contacts.find((c) => c.emails.some((e) => e.toLowerCase() === g.email.toLowerCase()));
    const [ic, label] = STATUS[g.status || 'needs-action'] || STATUS['needs-action'];
    return h('div', { class: `guest s-${g.status || 'needs-action'}` }, h('span', { class: 'guest-ic', title: label }, icon(ic)),
      h('span', { class: 'guest-name' }, g.name || (contact && contact.name) || g.email, (g.name || contact) ? h('span', { class: 'sub' }, ` ${g.email}`) : null),
      h('span', { class: 'sub' }, g.status && g.status !== 'needs-action' ? label : ''),
      organising ? iconButton('x', `Remove ${g.email}`, () => { guests.splice(i, 1); drawGuests(); }) : null);
  }), guests.length ? h('p', { class: 'hint guest-count' }, `${guests.length + 1} people: ${guests.filter((g) => g.status === 'accepted').length + 1} going, ${guests.filter((g) => g.status === 'declined').length} not, ${guests.filter((g) => g.status === 'tentative').length} maybe, ${guests.filter((g) => !g.status || g.status === 'needs-action').length} waiting`) : null);
  // Every address typed is added or the reason it is not is shown;
  // nothing is dropped without a word.
  const addGuest = () => {
    const typed = guestIn.value.split(/[,;]+/).map((x) => x.trim()).filter(Boolean);
    if (!typed.length) { toast('Type a guest\'s name or email address first.'); guestIn.focus(); return; }
    const refused = [];
    const keep = [];
    for (const entry of typed) {
      // A name: the contact of that name, if there is exactly one.
      let email = entry.toLowerCase();
      let name = '';
      if (!email.includes('@')) {
        const exact = people.filter((p) => p.name.toLowerCase() === email);
        const found = exact.length ? exact : people.filter((p) => p.name.toLowerCase().includes(email));
        const names = new Set(found.map((p) => p.name));
        if (found.length === 1 || (names.size === 1 && found.length)) { email = found[0].email; name = found[0].name; } else {
          refused.push(found.length ? `More than one contact matches "${entry}"; choose one from the list.` : `No contact is called "${entry}"; type their email address.`);
          keep.push(entry);
          continue;
        }
      }
      if (!/^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(email)) { refused.push(`${entry} is not an email address.`); keep.push(entry); } else if (email === organizerAddress) refused.push(`${email} is the address the invitations come from: as the organiser you are on the event already. Invite another of your addresses to see it there too.`);
      else if (guests.some((g) => g.email.toLowerCase() === email)) refused.push(`${email} is invited already.`);
      else {
        const contact = people.find((p) => p.email === email);
        guests.push({ email, name: name || (contact ? contact.name : ''), status: 'needs-action' });
      }
    }
    if (refused.length) toast(refused.join(' '), { error: true, ms: 10000 });
    // What could not be added stays in the box, to be corrected.
    guestIn.value = keep.join(', ');
    suggest.hidden = true;
    drawGuests();
  };
  guestIn.addEventListener('keydown', (ev) => {
    if (!suggest.hidden && (ev.key === 'ArrowDown' || ev.key === 'ArrowUp')) {
      ev.preventDefault();
      pickAt = (pickAt + (ev.key === 'ArrowDown' ? 1 : picks.length - 1)) % picks.length;
      suggest.querySelectorAll('.suggest-row').forEach((r, n) => { r.classList.toggle('on', n === pickAt); r.setAttribute('aria-selected', String(n === pickAt)); });
      return;
    }
    if (ev.key === 'Escape' && !suggest.hidden) { ev.stopPropagation(); suggest.hidden = true; return; }
    if (ev.key === 'Enter' || ev.key === ',' || ev.key === ';') {
      ev.preventDefault();
      if (ev.key === 'Enter' && !suggest.hidden && picks[pickAt]) choose(picks[pickAt]); else addGuest();
    }
  });
  drawGuests();
  const guestBox = h('div', { class: 'guests' }, organising ? h('div', { class: 'guest-add' }, guestIn, suggest, button('Add', addGuest, { kind: 'text' })) : null, guestList,
    organising && !mail.configured ? h('p', { class: 'hint' }, 'To email invitations, set up your address under ', h('a', { href: '#/settings/invitations' }, 'Settings → Invitations'), '.') : null);

  const busy = h('select', { class: 'input', 'aria-label': 'Show as' }, h('option', { value: 'busy', selected: v.busy }, 'Busy'), h('option', { value: 'free', selected: !v.busy }, 'Free'));
  const status = h('select', { class: 'input', 'aria-label': 'Status' }, [['confirmed', 'Confirmed'], ['tentative', 'Tentative'], ['cancelled', 'Cancelled']].map(([k, l]) => h('option', { value: k, selected: v.status === k }, l)));

  // Times follow each other the way people expect: moving the start moves
  // the end with it, and an end before the start is put right.
  const timeBox = h('div', { class: 'times' });
  let span = (parseLocal(v.end) - parseLocal(v.start)) || 3600000;
  const value = () => {
    const isAll = allDay.checked;
    return {
      ...original,
      title: titleIn.value,
      allDay: isAll,
      start: isAll ? sDate.value : `${sDate.value}T${sTime.value || '00:00'}`,
      end: isAll ? (eDate.value || sDate.value) : `${eDate.value || sDate.value}T${eTime.value || '00:00'}`,
      timezone: zone.value,
      repeat: readRule(),
      location: location.value,
      url: url.value,
      description: description.value,
      reminders: [...reminders],
      busy: busy.value === 'busy',
      status: status.value,
      color,
      guests: guests.map(({ email, name }) => ({ email, name, status: '' })),
    };
  };
  const onStart = () => {
    if (allDay.checked) {
      if (!eDate.value || parseDay(eDate.value) < parseDay(sDate.value)) eDate.value = sDate.value;
    } else {
      const s = parseLocal(`${sDate.value}T${sTime.value || '00:00'}`);
      const e = new Date(s.getTime() + span);
      eDate.value = ymd(e);
      eTime.value = fmtLocal(e).slice(11, 16);
    }
    fillRepeat();
  };
  const onEnd = () => {
    if (allDay.checked) {
      if (parseDay(eDate.value) < parseDay(sDate.value)) eDate.value = sDate.value;
      return;
    }
    const s = parseLocal(`${sDate.value}T${sTime.value || '00:00'}`);
    let e = parseLocal(`${eDate.value || sDate.value}T${eTime.value || '00:00'}`);
    if (e < s) { e = new Date(s.getTime() + 3600000); eDate.value = ymd(e); eTime.value = fmtLocal(e).slice(11, 16); }
    span = e - s;
  };
  sDate.onchange = onStart;
  sTime.onchange = onStart;
  eDate.onchange = onEnd;
  eTime.onchange = onEnd;
  const layoutTimes = () => {
    sTime.hidden = eTime.hidden = allDay.checked;
    zoneButton.hidden = allDay.checked;
    if (allDay.checked) zoneRow.hidden = true;
  };
  const zoneButton = button('Time zone', () => { zoneRow.hidden = !zoneRow.hidden; }, { kind: 'text' });
  allDay.onchange = layoutTimes;
  add(timeBox, h('div', { class: 'time-row' }, sDate, sTime, h('span', { class: 'to' }, 'to'), eTime, eDate),
    h('div', { class: 'time-row' }, h('label', { class: 'check' }, allDay, h('span', {}, 'All day')), zoneButton, repeat),
    zoneRow, custom);
  layoutTimes();

  // ---- saving
  const back = () => go(calendarHome());
  // Whether to email the guests: asked when there are any (or some were
  // removed) and mail is set up.
  // Whether to email the guests, asked the way Google Calendar asks: who
  // would get what. Returns true (send), false (don't), 'setup' (save, then
  // set up mail) or null (go back to editing).
  const askNotify = async (form, verb = 'save') => {
    const before = (original.guests || []).map((g) => g.email);
    const now = (form.guests || []).map((g) => g.email);
    if (!organising || (!now.length && !before.length)) return false;
    const added = now.filter((g) => !before.includes(g));
    const removed = before.filter((g) => !now.includes(g));
    const strip = (x) => JSON.stringify({ ...x, guests: [], reminders: [], color: '' });
    const changed = route.id && strip(form) !== strip(original);
    const lines = verb === 'delete' ? ['Everyone invited gets a cancellation.']
      : [added.length ? `${added.length === 1 ? added[0] : `${added.length} new guests`} ${added.length === 1 ? 'gets' : 'get'} an invitation.` : null,
        removed.length ? `${removed.length === 1 ? removed[0] : `${removed.length} guests`} taken off ${removed.length === 1 ? 'gets' : 'get'} a cancellation.` : null,
        changed && now.length - added.length > 0 ? 'The other guests get the update.' : null].filter(Boolean);
    if (!lines.length) return false;
    return new Promise((resolve) => {
      let answer = null;
      const body = mail.configured ? lines.map((l) => h('p', {}, l))
        : [h('p', {}, 'The guests can only be emailed once your address is set up under Settings → Invitations.'), ...lines.map((l) => h('p', { class: 'hint' }, l))];
      dialog({
        title: verb === 'delete' ? 'Tell the guests?' : mail.configured ? 'Email the guests?' : 'Invitations are not set up',
        body,
        onclose: () => resolve(answer),
        actions: mail.configured
          ? [{ label: 'Back to editing' }, { label: 'Don\'t send', run: () => { answer = false; } }, { label: 'Send', kind: 'primary', run: () => { answer = true; } }]
          : [{ label: 'Back to editing' }, { label: 'Save without emailing', run: () => { answer = false; } }, { label: 'Set up email', kind: 'primary', run: () => { answer = 'setup'; } }],
      });
    });
  };
  const mailedToast = (r, what) => {
    if (!r || !r.mailed) return toast(what);
    const failed = r.mailed.failed || [];
    toast(`${what} ${r.mailed.sent ? `Emailed ${r.mailed.sent} guest${r.mailed.sent === 1 ? '' : 's'}.` : ''}${failed.length ? ` Not sent to ${failed.map((f) => `${f.to} (${f.error})`).join(', ')}.` : ''}`, { error: failed.length > 0, ms: failed.length ? 15000 : 6000 });
  };
  const save = async () => {
    const form = value();
    const target = Number(calPick.value);
    try {
      if (!route.id) {
        const notify = await askNotify(form);
        if (notify === null) return;
        const r = await post(`/calendars/${target}/events`, { tz: TZ, event: form, notify: notify === true });
        initial = '';
        mailedToast(r, 'Event saved.');
        refreshReminders();
        if (notify === 'setup') { go('#/settings/invitations'); return; }
        go(`#/calendar/${cal.view}/${form.start.slice(0, 10)}`);
        return;
      }
      let scope = 'all';
      if (data.repeats && at) {
        const ruleChanged = !sameRule(form.repeat, original.repeat);
        const moved = target !== calId;
        scope = await askScope('Edit', { allowOne: !ruleChanged && !moved, allowFollowing: !moved });
        if (!scope) return;
      }
      const notify = await askNotify(form);
      if (notify === null) return;
      const r = await put(`/events/${route.id}`, { etag: data.etag, tz: TZ, scope, at: at || null, calId: target, event: form, notify: notify === true });
      initial = '';
      mailedToast(r, 'Event saved.');
      refreshReminders();
      if (notify === 'setup') { go('#/settings/invitations'); return; }
      back();
    } catch (e) {
      if (e.data && e.data.conflict) toast(e.message, { error: true, action: { label: 'Reload', run: () => { initial = ''; showEventEditor(main, route); } } });
      else showError(e);
    }
  };
  const remove = async () => {
    let scope = 'all';
    if (data.repeats && at) {
      scope = await askScope('Delete');
      if (!scope) return;
    } else if (!await confirmDialog('Delete event', `Delete "${original.title || '(No title)'}"? It waits in the calendar's trash.`, 'Delete', { danger: true })) return;
    const notify = (original.guests || []).length && mail.configured ? await askNotify({ guests: [] }, 'delete') : false;
    if (notify === null) return;
    try {
      const r = await post(`/events/${route.id}/delete`, { etag: data.etag, tz: TZ, scope, at: at || null, notify: notify === true });
      initial = '';
      mailedToast(r, 'Event deleted.');
      back();
    } catch (e) { showError(e); }
  };

  const banner = prefs.pictures() ? scene(themeOf({ title: original.title, location: original.location })) : null;
  add(clear(main),
    h('div', { class: 'detail-head sticky' },
      iconButton('x', 'Cancel', back),
      h('h1', { class: 'grow' }, route.id ? 'Edit event' : 'New event'),
      route.id ? iconButton('more', 'More', (ev) => menu(ev.currentTarget, [{ label: 'Delete', icon: 'trash', danger: true, run: remove }])) : null,
      button('Save', save, { kind: 'primary' })),
    banner,
    h('form', { class: 'ev-form', onsubmit: (ev) => { ev.preventDefault(); save(); } },
      titleIn, timeBox,
      h('div', { class: 'ev-section top' }, icon('users'), guestBox),
      h('div', { class: 'ev-section' }, icon('pin'), location),
      h('div', { class: 'ev-section' }, icon('link'), url),
      h('div', { class: 'ev-section' }, icon('bell'), remBox),
      h('div', { class: 'ev-section' }, icon('calendar'), h('div', { class: 'ev-pair' }, dot, calPick, busy, status)),
      h('div', { class: 'ev-section top' }, icon('note'), description),
      h('button', { type: 'submit', hidden: true })));
  titleIn.focus();
  initial = JSON.stringify(value());
  current = () => JSON.stringify(value());
  main.addEventListener('keydown', (ev) => {
    if ((ev.ctrlKey || ev.metaKey) && (ev.key === 's' || ev.key === 'Enter')) { ev.preventDefault(); save(); }
  });
}
