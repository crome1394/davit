# AGENTS.md

Guidance for AI coding agents (and people) working on Davit. Read
[README.md](README.md) and the guides in [docs/](docs/) for what it does and
how it is deployed, and [ARCHITECTURE.md](ARCHITECTURE.md) for how it works
inside. This file covers how to work on it.

## What this is

A self-hosted contacts server (calendars are being added): CardDAV sync plus a web UI, a Rust (axum +
SQLite) binary with a plain-JavaScript UI embedded. People keep their whole
address book in it and sync it with phones, so **never losing or degrading a
contact matters more than any feature**.

## Layout

- `src/` Rust server; one module per concern (table in ARCHITECTURE.md).
- `web/` UI: `index.html`, `app.css`, ES modules in `web/js/`. No build
  step, no bundler, no npm.
- `tests/server.rs` whole-router tests; `tests/e2e/` browser tests.
- `deploy/` systemd unit, settings template, install and push scripts.
- `docs/` user guides.

## Build, run, test

```sh
cargo build                          # debug build; reads web/ from disk
DAVIT_DATA=/tmp/davit-dev DAVIT_ADDR=127.0.0.1:3941 DAVIT_ENV_FILE=/nonexistent \
  ./target/debug/davit user add demo # then run without arguments to serve
cargo test                           # unit tests and tests/server.rs
cargo clippy --all-targets           # pedantic lints are on; finish with none
tests/e2e/run.sh                     # browser tests on a throwaway server
cargo build --release                # embeds web/ in the binary
```

- A **debug** build serves `web/` from disk: UI changes need only a browser
  refresh. A **release** build must be rebuilt.
- Always use a throwaway `DAVIT_DATA`, never anyone's real contacts. Set
  `DAVIT_ENV_FILE=/nonexistent` so a local `/etc/davit.env` is not read.
- Before finishing: `cargo test`, `cargo clippy --all-targets` and
  `tests/e2e/run.sh` all clean.
- UI changes are checked in a real browser (`tests/e2e/` shows how: deno +
  `npm:puppeteer-core` + Chrome).

## What matters most

Three things, in this order. When they pull against each other, or against
a feature or a deadline, the earlier one wins.

1. **Data integrity.** Davit holds the only copy of someone's address book.
   A contact must never be lost, silently changed or left half-written.
2. **Security.** The data is personal and belongs to other people too (the
   contacts themselves). Nobody reads or changes it without signing in as
   its owner.
3. **Code quality.** The code is small enough for one person to hold in
   their head and must stay that way: clear, tested, free of warnings.

A change that weakens any of these needs the owner's explicit agreement,
stated in the commit message. "It is only used on a home network" is not a
reason: the code is published, and the next person may expose it.

## Rules

### 1. Data integrity

**Contacts must not degrade**
- A card is stored exactly as a client sent it. Do not normalise, reorder or
  reformat on `PUT`, and do not convert between vCard versions on the way
  out.
- Changes go through `vcard::Prop` setters, which drop a property's original
  text only when its content changes. Never rebuild a card from a `View`;
  patch with `contact::apply`. Keep the tests
  `untouched_card_round_trips_byte_for_byte`,
  `saving_an_unchanged_view_changes_nothing` and
  `web_edit_keeps_what_the_phone_wrote` passing, and add a case for any new
  field.
- A property Davit has no editor for is kept, never dropped. A new field in
  the editor must leave unknown parameters on its property alone.
- Rewriting many cards at once (converting 4.0 to 3.0, cleaning junk
  characters, downloading linked photos) happens only when the owner asks
  for it under Merge and fix, touches only the lines that need it, and
  leaves the earlier version in each card's history.

**Every write is consistent, and all-or-nothing**
- Every write to a card goes through `db::put_card`, `db::delete_card` or
  `db::move_card`, and every write to an event through `cal::put_event` or
  `cal::delete_event`. They keep the revision, tombstones, history and
  trash consistent; a direct `UPDATE` breaks sync.
- Events follow every rule here that speaks of contacts: stored exactly as
  sent, changed line by line, never deleted without a way back. Keep
  `untouched_calendar_round_trips_byte_for_byte` passing.
- Writes that belong together go in `db::atomic` (it nests). Never open a
  transaction any other way on the shared connection, and never leave an
  operation able to stop halfway with some of its writes kept.
- Never overwrite a newer version: sync requests honour `If-Match` /
  `If-None-Match`, web saves send the ETag they loaded. Keep both.

**Nothing is deleted without a way back**
- Cards go to `trash`, overwritten versions to `history`. Only the owner
  emptying the trash (or its age limit) removes a contact for good, and
  then its history goes with it.
- Anything that removes data wholesale refuses or backs up first: an
  address book is deleted only when its trash is empty, an account only
  after a backup is written, the database is replaced only with the server
  stopped (`db::lock_data_dir`) and the old file kept.
- Schema changes are a new numbered step in `db::migrate` with
  `SCHEMA_VERSION` bumped. They upgrade existing databases in place, never
  drop or rewrite contact data, and are covered by a test that upgrades a
  database from the previous version.

**Sync must stay correct**
- `/dav/` follows RFC 4918, 6352, 4791, 6578 and 5397. Check a change against the
  RFC and against what DAVx5 actually sends, and extend `tests/server.rs`.
- An unknown property in `PROPFIND` gets a `404` propstat, not an error.
- Labels must keep working under both DAVx5 group methods (`labels.rs`).
- A sync token names a revision of one address book in one database
  (`sync_epoch`). Anything that changes what revisions mean must change the
  epoch.

### 2. Security

**Who may do what**
- Sync clients authenticate with sync passwords only. The account password
  must never be accepted on `/dav/`, and a sync password never on `/api/`.
- Every `/api/` handler that touches data takes `Auth`, and looks books and
  cards up through `book_of` / `card_of` / `cards_in`, which scope them to
  the signed-in account. Never query a card by bare id.
- Administrator-only handlers call `auth.admin()` first. Anything that
  changes or removes another account also re-checks the administrator's
  own password (`verify_current`). No handler may show one account's
  contacts to another, administrators included.
- Wrong guesses are limited per client address, not per account: a
  per-account lock lets anyone who knows a user name lock its owner out.

**What comes in is untrusted**
- A request body is only read after sign-in, with a cap that fits the
  route (`dav::handle`, the `/login` route). Keep it that way for any new
  route that takes a body.
- Request XML is parsed by `xml::parse`, which refuses document type
  declarations. Do not swap in a parser that expands entities.
- Any name from a request that becomes a path is validated first
  (`backup::valid_name`, `db::valid_href`, `db::valid_slug`).
- Uploaded pictures are re-encoded (`photo::normalize`); stored pictures are
  served only if `photo::safe_type` recognises them.
- No inline scripts, styles or `on…=` attributes: the
  Content-Security-Policy forbids them. Build DOM with `h()` from
  `web/js/dom.js`; never put contact data through `innerHTML`.
- Anything from a request that is written back into a response (an XML
  element name, a header) is checked or escaped first.

**What goes out is deliberate**
- The server makes outbound requests in one place, `fetch.rs`: linked
  photos when the owner asks, and subscribed calendars when added and on
  their schedule. Never fetch a URL from a card or event during sync or
  import, never loosen the fence (`https` only, public addresses only,
  checked at connect time), and never log a subscription's address.
- Connections are capped and timed (`serve.rs`); do not go back to an
  accept loop without limits.
- Mail: the password is sealed (`mail::seal`) and never logged, returned or
  put in a backup. A message that arrives is untrusted: act on calendar
  messages only, only from the guest or organiser they concern, never on
  one the provider marked as forged. Send with no database lock held.

**Secrets and libraries**
- Use the existing crates for cryptography (`argon2`, `sha2`, `hmac`,
  `age`); never hand-roll it or weaken parameters. Secrets are stored
  hashed; only show them once, and never log them.
- When `cargo audit` lists a new advisory, work out whether it can be
  reached and add a line to `NOTES` in `src/about.rs`; the Server tab shows
  advisories without one as "not assessed".
- No new runtime dependencies without a strong reason, and no third-party
  JavaScript at all. Rust crates must be permissively licensed (MIT /
  Apache-2.0 / BSD or similar).
- Failed sign-ins log one line starting `auth failure`; keep its shape, log
  watchers match it.
- The only `unsafe` is the one block in `main.rs`. Do not add another
  without the owner's agreement.

**Nothing private in the repository**
- No real host names, addresses (private ranges included), user names,
  passwords or contact data in code, tests, docs or commit messages. Use
  `example.com`, `192.0.2.x` and the made-up people in
  `tests/e2e/demo.vcf`.
- Installation-specific values live in `/etc/davit.env` on the server.
  Scripts take the server as an argument.

### 3. Code quality

**Every change is proven**
- A change is finished when `cargo test`, `cargo clippy --all-targets`
  (read the whole output; zero warnings, at every commit, not only the
  last) and `tests/e2e/run.sh` are clean.
- A bug fix comes with a test that fails without the fix. A new behaviour
  comes with a test named for the behaviour
  (`a_lockout_follows_the_guesser_not_the_account`).
- Anything a person can click is clicked by a browser test, down to the
  request it sends. A handler tested only through its address says nothing
  about whether the button calls that address.
- Tests assert what must *not* happen as well: the untouched card is still
  byte-for-byte the same, the other account still cannot see it, the failed
  operation left nothing behind.
- Test with made-up data on a throwaway `DAVIT_DATA`. Never run a command
  that changes data against a real installation to see what it does.

**Errors are handled, not hoped away**
- No `unwrap()` or `expect()` on anything that comes from a request, a
  file or the database. They are for invariants the code itself
  guarantees, with the reason in the message.
- An error either reaches the person as a sentence saying what happened
  and what to do, or reaches the log with enough context to find its
  cause. Never swallow one silently.
- A function that can fail partway says in its comment what state it
  leaves behind, and that state is safe.

**Small, plain, consistent**
- One module per concern (table in ARCHITECTURE.md). Before adding a
  helper, look for the one that already does it.
- Database work is synchronous under `state.db.lock()`; never hold the lock
  across an `.await`. Slow CPU work goes in `spawn_blocking`, and long work
  must not hold the lock while it runs.
- Messages shown to users say what happened and what to do, in plain words.
- The UI must work at phone width and in light and dark themes (colours
  come from CSS variables).
- Comments explain *why*, briefly. Match the surrounding style.

**Docs and history**
- Update the guides in `docs/` (behaviour), `ARCHITECTURE.md` (internals)
  and `CHANGELOG.md` (under Unreleased) in the same change as the code.
  `README.md` stays a short overview with tables; details go in `docs/`.
- One logical change per commit, with a message that says what changed for
  the person using Davit.
- Report what was and was not verified. "Tests pass" is not "it works on a
  phone"; say which one is meant.

## Deployment notes

- Production runs as the `davit` system user with data in `/var/lib/davit`
  and settings in `/etc/davit.env`. `deploy/install.sh` backs up before an
  upgrade; migrations run at start.
- Do not run deploy commands, SSH into a server, or push to remotes unless
  the owner asks.
