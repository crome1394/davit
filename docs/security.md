# Security

What protects your contacts, what Davit leaves to you, and what it does not
do.

## Recommended setup

| Do | Why |
|---|---|
| Keep Davit off the public internet: reach it over a VPN or your LAN | Nothing to attack is the strongest defence |
| Serve it over HTTPS through a reverse proxy | Sync passwords and sessions travel in the request |
| Set `DAVIT_ALLOW_FROM` to the proxy's address | No plain-HTTP access around the proxy |
| Set `DAVIT_TRUSTED_PROXIES` and `DAVIT_HOSTS` | Correct client addresses; answers only to its own name |
| Turn on two-step sign-in (Settings → Security) | A stolen password alone does not open the web UI |
| Set `DAVIT_BACKUP_PASSPHRASE` | Backups that leave the server are unreadable without it |
| Encrypt the server's disk or dataset | Protects the database if the disk is taken |

## Signing in

| | |
|---|---|
| Account password | Stored as an Argon2id hash. At least 10 characters |
| Two-step sign-in | Time-based codes from any authenticator app, plus ten one-time recovery codes |
| Sessions | Random token in an `HttpOnly`, `SameSite=Strict`, `Secure` cookie; listed and revocable under Security |
| Sync passwords | Random, per device, shown once, stored hashed. Work for sync only, never for the web UI |
| Dashboard keys | Random, per dashboard, shown once, stored hashed. Read only the dashboard addresses of their own account: never sync, sign in or change anything |
| Calendar feeds | The address holds a random key, per feed, shown once, stored hashed, never logged by Davit. It reads that one feed and nothing else. Your reverse proxy may log addresses: see [feeds.md](feeds.md#keeping-the-address-private) |
| Wrong guesses | Five free, then a lockout that doubles up to an hour, per client address (so knowing your user name is not enough to lock you out); website and sync are counted separately |
| Lost authenticator | A recovery code, or on the server: `davit user reset-2fa <name>` |

Changing the account password signs every other browser out. Sync
passwords are separate and keep working until revoked.

## The server

- **Contact data cannot run code.** Names, notes and imported files are
  only ever shown as text. A strict Content-Security-Policy allows nothing
  but Davit's own script and style files, as a second line of defence.
- **Photos** uploaded in the browser are decoded and re-encoded as JPEG.
  Photos that arrive by sync are stored as sent but only served if they
  really are JPEG, PNG, GIF, WebP or BMP.
- **Davit calls out only when you ask.** Syncing and importing never
  contact another server. Two things do: **Download photos** under Merge
  and fix, which fetches photos that contacts hold as web links, and
  **subscribed calendars**, which are fetched when you add one and then on
  the schedule you chose. Both accept `https` addresses only and refuse any
  address that is not on the public internet (the check is made when
  connecting, so a redirect or a crafted host name cannot reach your
  network). Photos are re-encoded like any upload; a subscription's address
  is never written to the log, since it often works as a password.
- **Administrators** can add and remove accounts and reset another
  account's password or two-step sign-in, each time after entering their
  own password again. They cannot read another account's contacts through
  the web interface. Backups hold every account, so the backup passphrase
  protects everyone's contacts.
- **Mail passwords** (for invitations) are stored sealed with a key kept in
  `<data>/mail.key`, never in the database, so a backup does not carry a
  usable password. Only the administrator may point Davit at a mail server
  inside the network. Davit reads the inbox read-only and acts only on
  calendar messages from the guest or organiser concerned, skipping those
  the provider's checks marked as forged.
- **Cross-site requests** are refused: the session cookie is not sent from
  other sites, and changes need a header other sites cannot add.
- **Request parsing**: XML with a document type declaration is refused;
  sizes are limited.
- **Accounts are separate.** Every lookup is scoped to the signed-in
  account, on the web and over sync.
- **The process** runs as its own unprivileged user under a systemd sandbox:
  read-only system, no devices, no new privileges, write access to its data
  folder only.
- **The activity log** (Settings → Security) records sign-ins, refusals,
  sync-password and two-step changes, imports, exports and backup actions,
  with address and app. Failed sign-ins also go to the system log as lines
  starting `auth failure`, in a fixed shape a tool like fail2ban can match.

## What Davit does not do

- **End-to-end encryption.** The server must read contacts to sync and
  search them, so they are stored readable in its database. Disk encryption
  protects a stolen disk, not a compromised running server.
- **TLS.** That is the reverse proxy's job.
- **Passkeys.** Planned; two-step codes are the second factor for now.
- **Sharing between accounts.** Each account sees only its own address
  books.

## Reporting a problem

Open an issue without sensitive details and ask for a private channel.
