# Changelog

All notable changes to Davit. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- Calendar feeds: **Settings → Feeds** makes a private `.ics` address where
  a program such as Homepage can read your calendars and birthdays. Each
  feed has its own address, can be limited to some calendars or to "busy",
  leaves out guests, reminders and attachments, and can be revoked
  (docs/feeds.md).
- Birthdays and anniversaries on the phone: **Settings → Notifications →
  Offer phones a Birthdays calendar** adds a read-only calendar for DAVx5
  and other sync apps, with a reminder on the day and, if wanted, some days
  ahead.
- A read-only dashboard API for Homepage and the like (docs/dashboard.md):
  totals, today's events, what is coming up and birthdays, plus a status
  that warns when the phone has stopped syncing or a backup is overdue.
  Each account makes its own dashboard keys in **Settings → Dashboards**;
  a key reads only those addresses, for its own account, and cannot sync,
  sign in or change anything.
- A map button after each address on a contact's page opens it in Google
  Maps in a new tab.
- **Keep filters next time** (in the Labels menu, or the pin beside the
  filters) saves the list's filters with the account, so they are still
  set when Davit is opened again.
- **Settings → Appearance → Start page** chooses whether Davit opens on
  contacts or the calendar.
- Filter the contact list on any field (**Filter** above the list):
  contains, doesn't contain, is, starts with, is empty, isn't empty, plus
  starred and photo. Conditions show as chips and combine with the labels
  filter. The server re-indexes the list fields once at start to include
  every field; contacts are not changed.
- Filter the contact list by label (any or all of several, or contacts
  without a label) with the **Labels** button above the list.
- Previous and next arrows on a contact's page go through the contacts in
  the order the list showed them (also J/K or ←/→). Back returns to the
  list at the last contact seen.
- Double-click a value on a contact's page to edit it in place, without
  opening the editor; Enter or clicking elsewhere saves, Escape cancels.
  Empty fields can be filled in the same way, and **+** adds another phone,
  email and so on. Saving checks the contact has not changed elsewhere.
- A contact's page lists every field, empty ones too (shown with a dash),
  in sections: contact details, name, work, personal and more. The ⋮ menu
  can hide the empty ones.
- The contact list's columns can be chosen and reordered (**Choose
  columns…**): besides email, phone, job and labels there are company, job
  title, department, nickname, birthday, address, city, country, website,
  related person, notes, all emails, all phones and last changed. The
  database is upgraded on start (schema 6) to index these fields; contacts
  themselves are not changed and phones see nothing new.
- Labels for several selected contacts open a list that shows which labels
  all or some of them have, and can take a label away from all of them as
  well as give it. Changes apply together with **Apply**.
- A picture can be pasted into the contact editor (Ctrl+V) or dropped on
  the photo to set it. Text pasted into a field stays text.

### Fixed

- The sidebar listed no calendars of yours when Davit was opened or reloaded
  on some pages, such as **Settings → Notifications**.
- The calendar browser test of dragging an event failed when run in the
  afternoon: the week view opens scrolled to the current time, which hid
  the morning event under the header. The test now brings the event into
  view first. Dragging itself was never broken.
- Editing a contact that has a display name but no separate first and last
  name (some apps write only that) no longer replaces the name with its
  company, email address or phone number, and such a contact can be saved
  even when it has nothing else.
- Back no longer loops between a contact and its editor. Saving or
  cancelling returns to where the editor was opened from, and Back from a
  contact returns to the list scrolled to the same place, with that
  contact's row focused. Back after deleting a contact no longer opens the
  deleted contact.
- Shift-click selects exactly the rows between the two clicks. Before, a
  range started from a starred contact took in the wrong rows (starred
  contacts are listed twice), and a shift-click could do nothing at all
  after the selection was cleared. Shift-clicking a selected row now
  deselects the range, and Shift+J/K or Shift+↓/↑ extends the selection
  from the keyboard.

### Changed

- Labels have the familiar label symbol (a tag with a pointed end, as in
  Google Contacts) instead of a luggage tag.
- The icon (browser tab, header, sign-in page and notifications) is deep violet
  instead of teal, so it is easier to tell apart from other apps. The
  default accent colour is unchanged.

### Security

- Libraries updated for 17 published advisories: mail sending (lettre),
  JSON, web addresses and backup encryption (age 0.13). Existing backups
  and saved mail passwords still open. Three notices remain, all about
  libraries that are no longer maintained rather than known flaws; the
  Server tab says why each one stays.
- Connections are limited: at most 256 open at once, 150 seconds to send a
  request's headers (which also closes idle connections), and 5 minutes
  for a whole request. Before, a client could hold any number open for
  ever.

- Wrong-password lockouts apply to the address the guesses come from, no
  longer to the account as well: knowing a user name is not enough to lock
  its owner out of the website or stop their phone syncing.
- A two-step code can no longer be accepted twice by two sign-ins sent at
  the same moment.

- Sync requests are signed in before any of their body is read, and bodies
  are capped: 1 MB of XML, `DAVIT_MAX_CARD_MB` (10) per contact, 16 KB for
  the sign-in form. Before, anyone who could reach the port could make the
  server hold 64 MB per connection.

### Added

- **Time format** (Settings → Appearance): 12-hour, 24-hour, or as the
  device does. Davit's own time field replaces the browser's (which follows
  the browser's language only): type a time in either form or pick one.

- **Working hours** (Settings → Calendar): hours and weekdays outside them
  are shaded in the day and week views; events can still be placed there.

- **Notifications**: while Davit is open in a browser tab, event reminders
  (and, if wanted, birthdays and anniversaries at a set time) appear as
  system notifications, with an optional soft chime; without the browser's
  permission they appear inside the page. Settings → Notifications also
  holds the default reminders for new timed and all-day events.

- **Invitations by email**, with any provider that offers SMTP and IMAP with
  an app password (presets for Gmail, iCloud, Yahoo, Fastmail, Outlook.com;
  any other by its settings): guests in the event editor; invitations,
  updates and cancellations sent from your own address in the standard
  form calendars answer with Yes, No and Maybe; your answers to others'
  invitations sent to the organiser; the inbox read every ten minutes for
  guests' answers and for invitations to you (added to your calendar) and
  their cancellations. Settings → Invitations.

- **Subscribed calendars**: show any calendar published by address (`.ics`
  or `webcal://`), such as a family calendar kept at Google, Outlook or
  iCloud, or public holidays. Read-only, refreshed on a schedule you choose
  (hourly to weekly) or by hand; an event can be copied into your own
  calendar. Managed from the sidebar's **Other calendars** or Settings →
  Subscriptions.

- **Right-click an event** for a quick menu: answer an invitation yes, no or
  maybe; give it a colour; edit; delete. Answering works on events where
  one of your addresses is a guest.

- **Event colours**: an event can have its own colour (stored as RFC 7986
  `COLOR`, so phones show it as well).
- **Settings → Calendar**: seven colour themes for all of Davit (teal,
  ocean, forest, plum, sunset, rose, slate; light and dark), the first day
  of the week, the length and notification of a new event, and turning the
  pictures on event cards off.
- The week view shows the current time across the whole week, strongest on
  today.

- **Web calendar**: day, week, month and schedule views; a mini month and
  the list of calendars in the sidebar; quick create by clicking or dragging
  over empty hours; an editor with time zones, repeating (common choices
  and custom rules), notifications, place, link, busy or free; changing or
  deleting one occurrence, this and the following ones, or all; dragging
  to move and resizing; calendars with colours; each calendar's trash;
  `.ics` import (Google's export included) and export; birthdays and
  anniversaries from contacts; small animated pictures on event cards.

- **Calendars over CalDAV** (RFC 4791): every account has a calendar that
  phones can sync events with, the same way as contacts: discovery through
  `/.well-known/caldav`, `calendar-multiget`, `calendar-query` with a
  period (repeating events included), `sync-collection`, and creating,
  renaming, colouring and deleting calendars from a client. Events are
  stored exactly as sent; deleted ones go to a trash and changed ones keep
  their earlier versions. Events only: tasks are declined. There is no
  calendar in the web interface yet.
- Backups hold every event as a plain `.ics` file beside the contacts.

- **Merge and fix** finds contacts with invisible junk characters (control
  codes, stray zero-width spaces) and cleans them on request.

- Sync protocol: `GET` answers "not modified" to a client that already has
  the version, `sync-collection` honours a client's `limit` and continues
  from where it stopped, a cut-short query says so, and `COPY` / `MOVE`
  of a contact work (the `DAV` header claimed them before they existed).

- **Settings → Accounts** (administrators): list the accounts, add one,
  set a new password for someone, turn off their two-step sign-in, or
  delete an account (a backup is written first). Every change asks for
  the administrator's own password, and none of it shows another account's
  contacts.

- **Your own contact**: mark the contact that is you (a contact's ⋮ →
  "This is me", or Settings → Account) and its photo becomes your picture
  in Davit. Only the link is stored; the contact, the user name and the
  password are untouched.

- **Settings → Server** (administrators): gauges for disk, memory, the
  largest address book against the memory one sync answer needs, and the
  largest contact against its upload limit, each turning amber at 70% and
  red at 90% with what to do. Below them, every library the build is made
  of and the known problems in them as of the build, each with whether it
  affects Davit.

- **Settings → Backups** explains the encryption passphrase: where it is
  set, how to change it, and what happens to older backups. Restoring a
  backup made under an earlier passphrase now asks for that passphrase.

- **Download linked photos** (Merge and fix): photos that an import left as
  web links, as a Google export does, are downloaded and stored inside
  their contacts. Only on request, `https` only, public addresses only.

- **Letter strip** on the right of the contact list: click `#` or a letter
  to jump to the first contact filed under it.

### Changed

- Guests work as in Google Calendar: invite by name or address with
  suggestions from contacts, your own other addresses included; the
  organiser is listed first; saving asks whether to email, and only the
  people concerned are emailed (invitations to new guests, cancellations to
  removed ones, updates only when the event changed).

- Settings are grouped in a list down the side: General (shared), Contacts,
  Calendar and Administration. The colour theme moved to Appearance.

- A new icon: a "D" with calendar rings, now that Davit keeps calendars too.

- `AGENTS.md` is organised around data integrity, security and code
  quality, in that order, with the rules each one implies.

- Only vCard 3.0 is offered to sync clients, so apps that can write either
  version (DAVx5) write the one every app, Apple's included, can read.
  **Merge and fix** offers to convert contacts already stored as 4.0.

- Backups no longer pause the server while they are zipped and encrypted;
  the database is only held for the moment it takes to copy it.
- The backup taken before each upgrade is tagged `upgrade` and only the
  newest three are kept, so upgrades no longer fill the disk.

- An import, a restore from a backup and a restore from the trash each run
  as one transaction: much faster for large files (one write to disk, not
  one per contact) and never left half done.

- The sync settings and the new-sync-password dialog say which DAVx5
  contact group method to choose (per-contact categories) and why.

### Fixed

- Adding a guest who could not be added (your own address, someone already
  invited, something that is not an address) did nothing; it now says why.

- A dialog's button stayed disabled after its action failed.

- The **Convert** button under Merge and fix called an address the server
  does not have and failed with "405".

- Sync protocol details: a `PROPFIND` without a `Depth` header covers the
  collection's members (RFC 4918), `/dav/principals/` and
  `/dav/addressbooks/` answer under their own addresses, `If-Match`
  compares strongly, and odd property names are no longer echoed back.

- Deleting a contact for good (emptying the trash, or its age limit) now
  also removes that contact's saved earlier versions.

- `davit restore` refuses to run while the server is running on the same
  data folder (it used to replace the database underneath it), and a
  second server on the same folder refuses to start.

- Deleting an address book no longer takes the contacts in its trash with
  it: a book can only be deleted once its trash is empty too.

- **Merge and fix** no longer suggests merging two differently named people
  because they share a phone number or email address. A shared detail now
  counts only when the names agree or one card has no name.

## [0.1.0] - 2026-11-14

First version.

### Added

- **CardDAV server** (RFC 6352): discovery through `/.well-known/carddav`,
  `PROPFIND`, `REPORT` (`sync-collection`, `addressbook-multiget`,
  `addressbook-query`), `PUT`/`DELETE` with `If-Match` / `If-None-Match`,
  `MKCOL` and `PROPPATCH` for address books.
- **Lossless storage**: cards are kept exactly as uploaded. Edits in the web
  UI rewrite only the properties that changed; unknown properties,
  parameters and line folding are preserved.
- **Web interface**: contact list with search, sort and multi-select;
  contact page; editor for names, phones, emails, addresses, dates,
  websites, chat addresses, relations, custom fields, notes and photos;
  keyboard shortcuts; light and dark themes; phone layout.
- **Labels**, read both as `CATEGORIES` and as group cards, so they work with
  either DAVx5 group setting. Stars.
- **Merge and fix**: finds contacts sharing a name, email or phone number and
  merges them without dropping values.
- **Trash** (30 days by default) for deletions from the web UI and from sync
  clients; **history** of earlier versions of each contact with restore.
- **Import** of vCard 2.1, 3.0 and 4.0 with per-contact error reporting;
  **export** of one contact, a selection, a label or a whole address book;
  QR code for sharing a contact.
- **Several address books** per account; move contacts between them.
- **Security**: Argon2id password hashing; two-step sign-in (TOTP) with
  recovery codes; per-device sync passwords that cannot sign in to the web
  UI; wrong-guess lockout; activity log; session list with sign-out;
  strict Content-Security-Policy; cross-site request checks; allow-list of
  connecting addresses; host-name check.
- **Backups**: automatic and manual, optionally encrypted with a passphrase
  (age format), containing the database and every card as a `.vcf` file.
  Restore contacts from the browser, or the whole database with
  `davit restore`.
- **Deployment**: systemd unit with sandboxing, install script with a
  pre-upgrade backup and health check, `deploy/push.sh` to build locally and
  install over SSH.
