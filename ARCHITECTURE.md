# Architecture

How Davit works inside. For what it does, see [README.md](README.md); for
rules when changing it, [AGENTS.md](AGENTS.md).

## Overview

One Rust process (axum on tokio) with one SQLite database. It serves three
things on one port:

| Path | What | Who signs in how |
|---|---|---|
| `/dav/…`, `/.well-known/carddav` | CardDAV for sync clients | HTTP Basic with a sync password |
| `/api/…` | JSON API for the web UI | Session cookie |
| `/api/dashboard…` | Read-only totals and lists for dashboards (`dash.rs`) | A dashboard key (`X-Api-Key`), or the session cookie |
| `/feed/<key>.ics` | A calendar feed (`feeds.rs`) | The key in the address |
| everything else | The web UI's static files, embedded in the binary | none (the files hold no data) |

TLS is not Davit's job: it expects a reverse proxy in front.

```text
phone (DAVx5) ──┐
                ├─► reverse proxy (TLS) ─► davit ─► davit.db
browser ────────┘                           └────► backups/*.zip[.age]
```

## Source layout

| File | Responsibility |
|---|---|
| `src/main.rs` | Command line (`davit`, `davit user …`, `backup`, `restore`), startup, shutdown |
| `src/lib.rs` | Shared state (`App`), the router |
| `src/config.rs` | `DAVIT_*` settings; address ranges |
| `src/guard.rs` | Per-request checks: allowed peers, host names, real client address, security headers |
| `src/vcard.rs` | vCard text ⇄ list of properties; escaping, folding, vCard 2.1 upgrade |
| `src/contact.rs` | Properties ⇄ the editor's fields (`View`); patching, merging, search index, photos |
| `src/ical.rs` | iCalendar text: components, times and zones, where an event's repetitions fall |
| `src/event.rs` | Events ⇄ the web calendar's form (`View`); patching, and the three ways to change a repeating event |
| `src/cal.rs` | Calendars and events in the database: the same rules as cards (verbatim text, revisions, tombstones, trash, history) |
| `src/calapi.rs` | The web calendar's API: calendars, the events of a period (occurrences worked out on the server, in the browser's zone), edits by scope, trash, `.ics` import and export, birthdays from contacts |
| `src/itip.rs` | Invitations (iTIP): requests, cancellations and replies, and applying those that arrive |
| `src/mail.rs` | Each account's mail settings (password sealed with `mail.key`), sending through SMTP, reading the inbox for replies and invitations |
| `src/imap.rs` | The little IMAP the inbox check needs, over TLS |
| `src/subs.rs` | Calendars subscribed to by address: fetching on a schedule, one row per event, read-only listing and copying |
| `src/caldav.rs` | CalDAV: the calendar half of `/dav/`, behind the sign-in and limits of `dav.rs` |
| `src/feeds.rs` | Calendar feeds: made, listed and revoked by their account; the `.ics` text, built from a list of properties allowed out |
| `src/bdays.rs` | Birthdays and anniversaries from the contacts: their dates, and the read-only calendar of them that `caldav.rs` offers phones, worked out on each request |
| `src/labels.rs` | Labels across `CATEGORIES` and group cards |
| `src/db.rs` | Schema, migrations, every SQL statement |
| `src/dav.rs` | The CardDAV protocol |
| `src/xml.rs` | Reading WebDAV request XML; escaping for responses |
| `src/api.rs` | The web UI's JSON API |
| `src/dash.rs` | The dashboard API: dashboard keys (made, listed, revoked by their account) and the read-only totals, today's events, coming events and birthdays they read |
| `src/auth.rs` | Passwords, session tokens, sync passwords, TOTP, the wrong-guess limit |
| `src/about.rs` | The Server tab: usage gauges, the library list (from `Cargo.lock`) and the advisories found at build time |
| `src/serve.rs` | The accept loop: connection cap, header deadline, graceful stop |
| `src/photo.rs` | Decoding and re-encoding uploaded pictures |
| `src/fetch.rs` | Downloading a photo a card holds only as a link; the only outbound request, on the owner's request, to public `https` addresses |
| `src/backup.rs` | Backup files, encryption, restore, the background scheduler |
| `src/web.rs` | Serving `web/` |
| `web/` | The UI: `index.html`, `app.css`, ES modules in `web/js/` (`calendar.js` the calendar views, `calendit.js` its editor, `themes.js` the event pictures, `notify.js` reminders in the browser). Pages are `#/` routes; each history entry records how many Davit pages lie behind it (`depth`) and the list's entry its scroll position and opened row, so Back returns to the same place and never leaves Davit |

## The rule that prevents degradation

A sync client and the web UI edit the same contact. If either rewrote the
card in its own words, details the other does not understand would be lost a
little more with every round trip. Davit avoids that in three places.

**1. The stored text is the upload.** `PUT` stores the request body byte for
byte (`db::put_card`). `GET` returns it. The `ETag` is a hash of that text,
so the ETag a client receives after uploading stays valid. The one exception
is a card without a `UID`: one is added, and the response then carries no
ETag so the client fetches the stored version.

**2. Parsing keeps the original lines.** `vcard::parse_one` turns a card into
`Prop`s, each remembering its original text (`raw`), folding included.
`VCard::to_text` writes `raw` back for every property nobody touched. Only a
property that was changed (`set_value`, `touch`) is formatted afresh. Parsing
and re-serialising an unmodified card reproduces it exactly; a test asserts
this.

**3. The editor patches, it does not regenerate.** `contact::view` describes
a card as fields; every repeatable entry (a phone, an email) carries `ref`,
the index of the property it came from. `contact::apply` receives the edited
fields and, for each entry, changes that property only if its value or label
differs. Entries without `ref` are appended; properties whose entry is gone
are removed. Properties Davit has no field for are never looked at. The API
requires the card's current ETag, so `ref`s always refer to the text they
were computed from.

Imports are the deliberate exception: vCard 2.1 is upgraded to 3.0 on the
way in, because the file is being converted at the user's request.

## Data model

SQLite, one file, WAL mode, `synchronous=FULL`. Schema version in
`PRAGMA user_version`; `db::migrate` upgrades in numbered steps.

| Table | Holds |
|---|---|
| `users` | Account, Argon2id hash, TOTP secret, hashed recovery codes, UI settings (JSON) |
| `sessions` | SHA-256 of each browser session token, expiry, last address |
| `app_passwords` | SHA-256 of each sync password, label, last use |
| `dashboard_keys` | SHA-256 of each dashboard key, label, the zone its days are counted in, last use. Its own table, so a dashboard key is never taken for a sync password |
| `feeds`, `feed_calendars` | SHA-256 of each feed's key, what it shows, last use; the calendars of a feed that does not include every one |
| `addressbooks` | Per user; `rev` counts every change (the sync revision) |
| `cards` | The vCard text, its `href`, `uid`, `etag`, the `rev` it last changed at, and columns derived from the text for the list and search |
| `tombstones` | `href` and `rev` of deleted cards, for incremental sync |
| `trash` | Deleted cards, restorable |
| `history` | Previous versions of each card (25 per card) |
| `labels` | Labels created in the UI that no contact carries yet |
| `audit` | Sign-ins, refusals and administrative actions |
| `meta` | Small values such as the time of the last automatic backup |

`users.me_uid` (schema 2) is the UID of the contact an account marked as
its owner; it is looked up among that account's own address books only.

Every change to a card goes through `db::put_card` or `db::delete_card`,
which in one transaction bump the book's `rev`, stamp the card (or a
tombstone) with it, and file the old version in `history` or `trash`.
Storing identical text is a no-op.

The derived columns (`name`, `emails`, `search`, …) are recomputed from the
text on every write by `contact::index`. They are a cache: the text is the
truth. `cards.extra` (schema 6) is a JSON object of the further fields the
list can show as columns (nickname, birthday, address, city, website,
notes, …) and filter on (`web/js/filters.js`), holding only those that are
filled in. `db::refresh_list_extra` rewrites it from the stored text at
start whenever `contact::LIST_EXTRA_VERSION` differs from the one in
`meta`, so adding a field means raising that number, not a schema step;
it changes no card, revision or ETag. Which columns the list shows is the
`columns` UI setting.

## Sync

`DAV:sync-token` is `urn:x-davit:sync:<epoch>:<book id>-<rev>`. A
`sync-collection` report with revision *N* returns cards with `rev > N` and
tombstones with `rev > N`; an empty token returns everything. A token for
another book, a future revision or another epoch gets the
`valid-sync-token` error, which makes clients start over. The epoch is a
random marker stored in `meta`; `davit restore` gives the restored database
a new one, because its revision numbers no longer mean what clients
remember. `getctag` carries the same epoch and revision for clients that
poll.

The birthday calendar has no revisions: it is made from the contacts on
each request, so it offers no `sync-token` or `sync-collection`. Its
`getctag` is a hash of its events' ETags; clients that see it change compare
the ETags themselves.

Conflicts are handled with ETags exactly as the RFC describes: `If-Match`
on update and delete, `If-None-Match: *` on create. The web UI's save sends
the ETag it loaded and gets `409` if the card moved on.

## Labels

Clients store groups either as `CATEGORIES` on each contact or as separate
group cards (`KIND:group` / `X-ADDRESSBOOKSERVER-KIND:group` with member
UIDs). DAVx5 offers both as a setting. `labels.rs` reads the union. When
writing, a label that has a group card is changed in that card; any other
label is written to `CATEGORIES`. Group cards are hidden from the contact
list. A star is the category `starred`, as in Google's exports.

## Sign-in

- **Account password**: Argon2id (library defaults), verified off the async
  threads. Unknown user names are checked against a decoy hash so both cases
  take the same time.
- **Sessions**: 256 random bits in an `HttpOnly`, `SameSite=Strict` cookie
  (`Secure` when the proxy reports HTTPS); the database stores a SHA-256.
- **Two-step**: TOTP (RFC 6238, SHA-1, 30 s, one step of drift). The last
  accepted step is stored so a code works once. Ten hashed recovery codes.
- **Sync passwords**: 125 random bits, shown once, stored as SHA-256 (a slow
  hash adds nothing to a random secret and would run on every sync request).
  They authenticate `/dav/` only.
- **Guess limit** (`auth::Limiter`): per client address, counted separately
  for the website and for sync so a phone retrying an old sync password
  cannot lock its owner out of the website; five free misses, then a
  doubling lockout up to an hour. In memory. Deliberately not per account:
  that would let anyone who knows a user name lock its owner out.
- **Request sizes**: a body is read only after sign-in. Sync requests take
  1 MB of XML or one contact up to `DAVIT_MAX_CARD_MB`; the sign-in form
  16 KB; the web interface's uploads up to `DAVIT_MAX_UPLOAD_MB`.
- **Connections** (`serve.rs`): at most 256 open, a deadline for request
  headers that also closes idle connections, and a deadline per request.

## Request guard

`guard::guard` wraps every route: refuses peers outside `DAVIT_ALLOW_FROM`
(loopback excepted), refuses host names outside `DAVIT_HOSTS`, works out the
real client address from `X-Forwarded-For` only when the peer is a trusted
proxy, and adds the security headers. The API adds a cross-site check: any
request that changes data must carry the `X-Davit` header and a matching
`Origin` if one is sent.

## Web UI

Plain ES modules, no build step, no third-party code. `dom.js`'s `h()`
builds every element, so contact data becomes text nodes and attributes,
never HTML. The Content-Security-Policy allows only same-origin scripts and
styles and no inline code. The list is fetched whole and filtered in the
browser; rows use `content-visibility` so thousands stay cheap. The UI polls
the list every 45 seconds and on window focus, and redraws only when the
book's revision moved.

## Concurrency

One `rusqlite::Connection` behind a `parking_lot::Mutex` in `App`. Handlers
lock it, do their work synchronously and release it; the guard is never held
across an `.await` (the compiler enforces this, the guard is not `Send`).
CPU-heavy work (password hashing, image decoding, backups) runs in
`spawn_blocking`. This is deliberate for a server with a handful of users:
it makes every multi-step change trivially atomic.

Writes that belong together run inside `db::atomic`, a nestable savepoint:
`put_card` and `delete_card` use it for one card, and an import or a
restore wraps the whole run, so it commits once and is never left half
done. A backup holds the connection only for `VACUUM INTO`; zipping and
encrypting work from that copy. While the server runs it holds a lock on
`<data>/davit.lock`, which `davit restore` and a second server respect.

## Backups

`backup::create` runs `VACUUM INTO` for a consistent copy of the live
database, then writes a zip: `manifest.json`, `davit.db`, and
`contacts/<user>/<book>/<file>.vcf` for every card. With a passphrase the
zip is encrypted with age (scrypt, work factor 15, about 32 MB of memory,
chosen to fit small containers). The scheduler wakes every 15 minutes,
backs up when the last automatic backup is older than the interval, prunes
old automatic backups, and empties expired trash, sessions and audit rows.

Two restores exist. In the browser, `restore_contacts` makes the signed-in
account's books match the backup's `.vcf` files; whatever it removes goes
to the trash and sync clients pick the result up as ordinary changes. On
the command line, `davit restore` swaps in the backup's `davit.db` and
keeps the old file beside it.

## Tests

| Where | What |
|---|---|
| unit tests in `src/*.rs` | Round trips, patching, merging, SQL behaviour, TOTP vectors, filters, backups |
| `tests/server.rs` | The whole router: a DAVx5-style sync session, web edits seen by sync, sign-in rules |
| `tests/e2e/` | The UI in headless Chrome against a throwaway server: `flows.ts` the main flows, `contacts.ts` the list, contact page and editor details, `calendar.ts` the calendar |
