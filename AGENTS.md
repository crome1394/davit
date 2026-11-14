# AGENTS.md

Guidance for AI coding agents (and people) working on Davit. Read
[README.md](README.md) and the guides in [docs/](docs/) for what it does and
how it is deployed, and [ARCHITECTURE.md](ARCHITECTURE.md) for how it works
inside. This file covers how to work on it.

## What this is

A self-hosted contacts server: CardDAV sync plus a web UI, a Rust (axum +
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

## Rules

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
- Every write to a card goes through `db::put_card` / `db::delete_card`.
  They keep the revision, tombstones, history and trash consistent; a direct
  `UPDATE cards` breaks sync.
- Deleting is always recoverable: cards go to `trash`, overwritten versions
  to `history`. Only the user emptying the trash (or its age limit) removes
  data for good.
- Never overwrite a newer version: sync requests honour `If-Match` /
  `If-None-Match`, web saves send the ETag they loaded. Keep both.
- Schema changes are a new numbered step in `db::migrate` with
  `SCHEMA_VERSION` bumped. They upgrade existing databases in place and
  never drop or rewrite contact data.

**Sync protocol**
- `/dav/` follows RFC 4918, 6352, 6578 and 5397. Check a change against the
  RFC and against what DAVx5 actually sends, and extend `tests/server.rs`.
- An unknown property in `PROPFIND` gets a `404` propstat, not an error.
- Labels must keep working under both DAVx5 group methods (`labels.rs`).

**Security**
- Sync clients authenticate with sync passwords only. The account password
  must never be accepted on `/dav/`, and a sync password never on `/api/`.
- Every `/api/` handler that touches data takes `Auth`, and looks books and
  cards up through `book_of` / `card_of` / `cards_in`, which scope them to
  the signed-in account. Never query a card by bare id.
- Use the existing crates for cryptography (`argon2`, `sha2`, `hmac`,
  `age`); never hand-roll it or weaken parameters. Secrets are stored
  hashed; only show them once.
- No inline scripts, styles or `on…=` attributes: the
  Content-Security-Policy forbids them. Build DOM with `h()` from
  `web/js/dom.js`; never put contact data through `innerHTML`.
- Uploaded pictures are re-encoded (`photo::normalize`); stored pictures are
  served only if `photo::safe_type` recognises them.
- The server makes outbound requests in one place, `fetch::picture`, and
  only when the signed-in owner asks to download linked photos. Never fetch
  a URL from a card during sync or import, and never loosen its fence
  (`https` only, public addresses only, checked at connect time).
- Request XML is parsed by `xml::parse`, which refuses document type
  declarations. Do not swap in a parser that expands entities.
- Any name from a request that becomes a path is validated first
  (`backup::valid_name`, `db::valid_href`, `db::valid_slug`).
- Failed sign-ins log one line starting `auth failure`; keep its shape, log
  watchers match it.

**Nothing private in the repository**
- No real host names, addresses, user names, passwords or contact data in
  code, tests, docs or commit messages. Use `example.com`, `192.0.2.x` and
  the made-up people in `tests/e2e/demo.vcf`.
- Installation-specific values live in `/etc/davit.env` on the server.
  Scripts take the server as an argument.

**Code style**
- When `cargo audit` lists a new advisory, work out whether it can be
  reached and add a line to `NOTES` in `src/about.rs`; the Server tab shows
  advisories without one as "not assessed".
- No new runtime dependencies without a strong reason, and no third-party
  JavaScript at all. Rust crates must be permissively licensed (MIT /
  Apache-2.0 / BSD or similar).
- Database work is synchronous under `state.db.lock()`; never hold the lock
  across an `.await`. Slow CPU work goes in `spawn_blocking`.
- Several writes that belong together go in `db::atomic` (it nests). Never
  open a transaction any other way on the shared connection.
- A request body is only read after sign-in, with a cap that fits the
  route (`dav::handle`, the `/login` route). Keep it that way for any new
  route that takes a body.
- Messages shown to users say what happened and what to do, in plain words.
- The UI must work at phone width and in light and dark themes (colours
  come from CSS variables).
- Comments explain *why*, briefly. Match the surrounding style.

**Docs**
- Update the guides in `docs/` (behaviour), `ARCHITECTURE.md` (internals)
  and `CHANGELOG.md` (under Unreleased) in the same change as the code.
  `README.md` stays a short overview with tables; details go in `docs/`.
- One logical change per commit.

## Deployment notes

- Production runs as the `davit` system user with data in `/var/lib/davit`
  and settings in `/etc/davit.env`. `deploy/install.sh` backs up before an
  upgrade; migrations run at start.
- Do not run deploy commands, SSH into a server, or push to remotes unless
  the owner asks.
