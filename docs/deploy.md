# Installing Davit

Davit is one binary plus a data folder. These steps install it as a systemd
service on Debian or Ubuntu (a Proxmox LXC works well) behind a reverse
proxy that provides HTTPS.

## What you need

| | |
|---|---|
| Server | Debian 12+/Ubuntu 22.04+, x86-64. 1 core, 256 MB RAM and 4 GB disk are plenty |
| Build machine | Rust 1.88+ (the server itself needs no toolchain) |
| Reverse proxy | Anything that terminates TLS: Caddy, nginx, Traefik |

## Install

From the build machine, with SSH access to the server as root:

```sh
deploy/push.sh root@192.0.2.10      # or a Host alias from ~/.ssh/config
```

The script builds a release binary, checks it can run on the server (see
below), copies it with the `deploy/` folder, and runs `deploy/install.sh`
there. The install script:

1. creates the `davit` system user and `/var/lib/davit` (data);
2. writes `/etc/davit.env` from the template, **only if it does not exist**;
3. on an upgrade, makes a backup with the new binary before replacing the old;
4. installs `/usr/local/bin/davit` and the systemd unit, and starts it;
5. waits until the server reports healthy, and fails loudly if it does not.

Then create your account on the server:

```sh
runuser -u davit -- davit user add yourname
```

`runuser -u davit` matters: it runs the command as the service's user, so
the files it creates stay writable by the service. Run as root, the command
refuses and tells you this. The first account is the administrator.

**About the build check.** A normal build links against the C library
(glibc) of the build machine and needs the server's to be at least as new
as what the binary uses. `push.sh` compares the two and stops before
copying if they do not fit. If `musl-gcc` and the
`x86_64-unknown-linux-musl` Rust target are installed, it builds a static
binary instead, which runs anywhere.

## Reverse proxy

Davit speaks plain HTTP. Put a TLS proxy in front; sync clients such as
DAVx5 expect HTTPS. With Caddy:

```caddy
contacts.example.com {
    reverse_proxy 192.0.2.10:3040
}
```

Then tell Davit about the proxy in `/etc/davit.env`:

| Proxy runs | Settings |
|---|---|
| on the same machine | `DAVIT_ADDR=127.0.0.1:3040` (the default), `DAVIT_TRUSTED_PROXIES=127.0.0.1` |
| on another machine | `DAVIT_ADDR=0.0.0.0:3040`, and `DAVIT_ALLOW_FROM` and `DAVIT_TRUSTED_PROXIES` set to the proxy's address |

and in both cases `DAVIT_HOSTS=contacts.example.com`. Apply with
`systemctl restart davit`.

Why each one:

- `DAVIT_ALLOW_FROM` makes Davit refuse every connection that does not come
  from the proxy, so nothing on the network can talk to it over plain HTTP
  behind the proxy's back. A refused attempt is logged with its address,
  which is how you find the right value if you guessed wrong.
- `DAVIT_TRUSTED_PROXIES` makes Davit believe the proxy's
  `X-Forwarded-For` / `X-Forwarded-Proto`. Without it every client appears
  to be the proxy, the wrong-password limit would lock everyone out
  together, and the sign-in cookie would not be marked `Secure`.
- `DAVIT_HOSTS` makes Davit answer only to its own name.

No special proxy configuration is needed for CardDAV: the proxy must only
pass all HTTP methods (`PROPFIND`, `REPORT`, …) and the `Authorization`
header through, which Caddy does by default.

## Settings

All settings are `DAVIT_*` variables in `/etc/davit.env`; the file lists
every one with its default ([template](../deploy/davit.env.example)). The
service reads it, and so do `davit …` commands typed in a shell.

| Setting | Default | |
|---|---|---|
| `DAVIT_DATA` | `/var/lib/davit` | Database and `backups/` |
| `DAVIT_ADDR` | `127.0.0.1:3040` | Address and port to listen on |
| `DAVIT_ALLOW_FROM` | anyone | Addresses or ranges allowed to connect |
| `DAVIT_TRUSTED_PROXIES` | none | Proxies whose forwarded headers are believed |
| `DAVIT_HOSTS` | any | Host names answered |
| `DAVIT_BACKUP_PASSPHRASE` | none | Encrypts backups ([backup.md](backup.md)) |
| `DAVIT_BACKUP_EVERY_HOURS` | `24` | Automatic backup interval; `0` = off |
| `DAVIT_BACKUP_KEEP` | `14` | Automatic backups kept |
| `DAVIT_TRASH_DAYS` | `30` | Days in the trash; `0` = forever |
| `DAVIT_SESSION_DAYS` | `30` | Idle days before a browser is signed out |
| `DAVIT_MAX_UPLOAD_MB` | `64` | Largest import, photo or backup upload in the web interface |
| `DAVIT_MAX_CARD_MB` | `10` | Largest single contact a sync client may upload |
| `RUST_LOG` | `info` | Log detail |

## Upgrading

Run `deploy/push.sh <server>` again. It backs up first, replaces the binary
and restarts; the database is upgraded on start. `/etc/davit.env` is never
overwritten: compare it with the template for new settings.

## Commands

```text
davit                         run the server
davit user add <name>         create an account
davit user passwd <name>      set a password (signs that account out everywhere)
davit user reset-2fa <name>   turn off two-step sign-in (lost authenticator)
davit user list
davit backup                  write a backup now
davit restore <file>          replace the database with a backup's copy
```

On the server, prefix them with `runuser -u davit --`.

## Looking at it

```sh
systemctl status davit
journalctl -u davit -f            # log
journalctl -u davit | grep 'auth failure'
```
