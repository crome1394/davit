# Backups and restore

## What a backup is

One zip file in `<data>/backups/`:

| Inside | For |
|---|---|
| `davit.db` | A complete, consistent copy of the database: accounts, contacts, history, trash, settings |
| `contacts/<user>/<book>/*.vcf` | Every contact as a plain vCard file, readable by any contacts app |
| `manifest.json` | Version and time |

So a backup restores Davit completely, and is still useful without Davit.

## Automatic and manual

| | |
|---|---|
| Automatic | Every `DAVIT_BACKUP_EVERY_HOURS` (24); the newest `DAVIT_BACKUP_KEEP` (14) are kept |
| Manual | **Settings → Backups → Back up now**, or `davit backup` on the server. Never removed automatically |
| Before upgrades | `deploy/install.sh` makes one before replacing the binary; the newest three are kept |

Only an administrator (the first account) sees the Backups tab.

**Backups sit on the same disk as the data, so on their own they do not
protect against losing that disk.** Keep a copy somewhere else. The least
effort is a scheduled Proxmox backup of the whole container to other
storage (Datacenter → Backup); otherwise download from the Backups tab now
and then, or copy `<data>/backups/` with your usual tool.

Backups do not contain `<data>/mail.key`, the key the invitation mail
passwords are sealed with. After restoring onto a new server, enter each
mail password again under Settings → Invitations.

## Encryption

Set `DAVIT_BACKUP_PASSPHRASE` in `/etc/davit.env` and restart. New backups
are then encrypted (`.zip.age`) in the standard
[age](https://age-encryption.org) format.

**Keep the passphrase somewhere other than the server.** Without it an
encrypted backup cannot be opened by anyone.

To open one by hand, anywhere:

```sh
age -d -o backup.zip davit-20260101-030000-auto.zip.age    # asks for the passphrase
unzip backup.zip
```

## Restoring contacts (in the browser)

**Settings → Backups → Restore** on a listed backup, or **Upload a backup**
first for a file from elsewhere.

This makes your address books match the backup: contacts in the backup are
restored, contacts that are not in it move to the trash. It is therefore
undoable (restore from the trash), and phones receive the result as
ordinary changes at their next sync. Accounts, passwords and settings are
not touched. It restores the signed-in account's contacts only.

A backup encrypted with a different passphrase than the server's asks for
it.

## Restoring everything (on the server)

To put the whole database back, including accounts and history:

```sh
systemctl stop davit
runuser -u davit -- davit restore /var/lib/davit/backups/<file>
systemctl start davit
```

The current database is not deleted: it is kept beside the new one as
`davit.db.before-restore-<time>`. The backup's database is checked before
anything is replaced.

After a full restore to an older state, sync clients are told their
bookmark is no longer valid and compare everything again. A contact created
on a phone after the backup is uploaded again by the phone; a contact
deleted on the phone after the backup comes back.

## Moving to another server

Install Davit on the new server, copy one backup over, run the full restore
above, and copy `/etc/davit.env`. Point the proxy at the new server.
