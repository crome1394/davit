# Davit

<img src="web/favicon.svg" width="96" align="right" alt="">

A self-hosted contacts and calendar server. Your address book and your
calendars live on your own machine, sync with your phone over CardDAV and
CalDAV, and have a web interface for everything else.

[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
[![Rust 1.89+](https://img.shields.io/badge/rust-1.89%2B-orange?logo=rust&logoColor=white)](https://www.rust-lang.org)
[![CardDAV: RFC 6352](https://img.shields.io/badge/CardDAV-RFC%206352-6D28D9)](docs/sync.md)
[![CalDAV: RFC 4791](https://img.shields.io/badge/CalDAV-RFC%204791-6D28D9)](docs/sync.md)
[![vCard 3.0 and 4.0](https://img.shields.io/badge/vCard-3.0%20%7C%204.0-6D28D9)](ARCHITECTURE.md)
[![Platform: Linux](https://img.shields.io/badge/platform-Linux-informational?logo=linux&logoColor=white)](docs/deploy.md)
[![Database: SQLite](https://img.shields.io/badge/database-SQLite-003B57?logo=sqlite&logoColor=white)](ARCHITECTURE.md)
[![Self-hosted](https://img.shields.io/badge/self--hosted-yes-2ea44f)](docs/deploy.md)
[![No JavaScript dependencies](https://img.shields.io/badge/JS%20dependencies-none-2ea44f)](AGENTS.md)

![The contact list](docs/screenshots/contacts.png)

## Features

| | |
|---|---|
| **Sync** | Standard CardDAV and CalDAV, built with DAVx5 in mind; incremental sync, conflict checks |
| **Calendar** | Day, week, month and schedule views; repeating events (change one, the rest, or all); drag to move; colours; birthdays from your contacts; `.ics` import from Google |
| **Invitations** | Guests by email through your own provider (Gmail, iCloud, Yahoo, Fastmail, any SMTP/IMAP); answers read back; subscribe to calendars by address |
| **Notifications** | Reminders on the phone through DAVx5, and in the browser while Davit is open |
| **Nothing lost** | Cards and events are stored as sent; an edit changes only the edited lines, unknown fields stay |
| **Contacts** | Names, phones, emails, addresses, dates, websites, chat, relations, custom fields, photos (paste or drop); every field on the page, edited in place with a double-click |
| **Organise** | Labels (both ways phones store groups), stars, search, sort, filters on labels and any field (kept if you like), your choice of columns, several address books |
| **Fix** | Finds duplicates and merges them without dropping a detail |
| **Undo** | Trash for 30 days for contacts and events (also for deletions made on a phone), history of every change |
| **Move** | Import vCard 2.1/3.0/4.0 (Google, Apple, phones); export one, some or all; QR code |
| **Dashboards** | A read-only API with its own keys for Homepage and the like: totals, today's events, birthdays, sync and backup health |
| **Feeds** | A private, revocable `.ics` address for programs that only take an address: chosen calendars, with details or only "busy" |
| **Security** | Argon2id, two-step sign-in, per-device sync passwords, guess limit, activity log |
| **Backups** | Automatic, optionally encrypted (age), plain vCards and `.ics` files inside; restore from the browser |
| **Small** | One binary with the UI built in; about 6 MB of RAM when idle |

## Screenshots

| Contact | Editor |
|---|---|
| ![A contact](docs/screenshots/contact.png) | ![Editing a contact](docs/screenshots/editor.png) |

| Filters | Columns |
|---|---|
| ![Filtered by label and email](docs/screenshots/filters.png) | ![Choosing the list's columns](docs/screenshots/columns.png) |

| Merge and fix | Phone sync |
|---|---|
| ![Duplicates](docs/screenshots/merge.png) | ![Sync settings](docs/screenshots/sync.png) |

| Calendar | An event |
|---|---|
| ![The week view](docs/screenshots/calendar.png) | ![An event's card](docs/screenshots/event.png) |

## Quick start

```sh
cargo build --release
export DAVIT_DATA=./data
./target/release/davit user add yourname     # asks for a password
./target/release/davit                       # http://127.0.0.1:3040
```

Sign in, open **Settings → Phone sync**, create a sync password and enter it
in your CardDAV app with the server address shown there.

For a real installation (systemd service, HTTPS through a reverse proxy)
see [docs/deploy.md](docs/deploy.md).

## Documentation

| | |
|---|---|
| [docs/deploy.md](docs/deploy.md) | Install on Debian/Ubuntu or a Proxmox LXC, reverse proxy, upgrades, settings |
| [docs/sync.md](docs/sync.md) | Connecting DAVx5 and other clients, groups, troubleshooting |
| [docs/usage.md](docs/usage.md) | The web interface: the list, filters, columns, editing, labels, merging, import/export, shortcuts |
| [docs/security.md](docs/security.md) | What protects your contacts, and what you should set up |
| [docs/backup.md](docs/backup.md) | Backups, encryption, restoring contacts or the whole database |
| [docs/feeds.md](docs/feeds.md) | Calendar feeds: a private address for Homepage's calendar and the like |
| [docs/dashboard.md](docs/dashboard.md) | The read-only dashboard API and its keys, with a Homepage example |
| [ARCHITECTURE.md](ARCHITECTURE.md) | How it works inside |
| [CHANGELOG.md](CHANGELOG.md) | What changed in each version |
| [AGENTS.md](AGENTS.md) | Rules for working on the code (people and AI agents) |

## Status

Version 0.1: contacts and calendars. Passkeys are planned.
The sync protocol is covered by automated tests that replay what a client
sends; test it with your own phone and a copy of your contacts before you
rely on it.

## License

[MIT](LICENSE)
