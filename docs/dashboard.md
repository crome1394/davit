# Dashboard API

A small, read-only API for dashboards such as
[Homepage](https://gethomepage.dev): an account's totals, today's events,
what is coming up and birthdays, and whether sync and backups are keeping
up.

## Keys

A dashboard reads with a dashboard key. Each account makes its own in
**Settings → Dashboards → Create dashboard key**. Davit shows the key once;
copy it into the dashboard's settings.

Send it as an `X-Api-Key: <key>` header (or `Authorization: Bearer <key>`).
Keep it out of addresses: proxies log them.

| | |
|---|---|
| **Reads only** | A key opens the four addresses below and nothing else: it cannot sign in to the page, sync, or change anything |
| **One account** | It reads the account that made it, never another. Server details (backups, advisories) are shown only for an administrator's key |
| **Its own zone** | "Today" is counted in the time zone of the browser the key was made in; `?tz=Area/City` on a request overrides it |
| **Kept as a hash** | Davit shows a key once; a lost one is revoked and replaced |
| **Wrong keys** | Five are free per address, then waits double from 30 s to an hour; each one logs an `auth failure kind=dashboard` line |
| **Revocable** | Settings → Dashboards lists each key with when and from where it was last used |

Someone signed in to the page can open the same addresses in the browser to
see what a dashboard gets for their account.

## Addresses

All are `GET` and answer JSON, with flat field names for a dashboard's
mappings. Times are Unix seconds. Every one takes `tz=` (a time zone such
as `America/New_York`) and `clock=12` for a 12-hour clock (24-hour
otherwise).

| Address | Gives |
|---|---|
| `/api/dashboard` | Totals and the state of things, below |
| `/api/dashboard/today?idle=Nothing+today` | `count` and `items`: today's events that have not ended, all-day ones first. With `idle`, one item with that text when there are none |
| `/api/dashboard/upcoming?days=7&limit=10` | `count` and `items`: events from now over `days` days (1 to 60) |
| `/api/dashboard/birthdays?days=30&limit=10` | `count` and `items`: birthdays and anniversaries from the contacts over `days` days (1 to 366) |

Lists answer at most `limit` items (1 to 50, 10 unless asked).

`/api/dashboard`:

| Field | |
|---|---|
| `status` | `ok`, or `warn: …` / `bad: …` with the reasons, below |
| `contacts`, `books`, `starred`, `duplicates`, `trash` | Contacts in all address books, starred ones, sets of likely duplicates (as **Merge and fix** finds them), contacts in the trash |
| `calendars`, `subscriptions` | How many |
| `events_today`, `events_left_today`, `events_week` | Events today, those not over yet, and those in the next 7 days |
| `next`, `next_in` | The next timed event ("Tomorrow 10:00 · Dentist") and how soon ("in 3 h"); `null` when none is in the next 7 days |
| `birthdays_week`, `next_birthday` | Birthdays in the next 7 days; the next birthday or anniversary ("Ada Lovelace turns 36 · Fri") |
| `sync_clients`, `last_sync`, `last_sync_ago` | Sync passwords, and the last time any of them synced |
| `mail` | Invitations by email: `off`, `ok`, or `failing` |
| `last_backup`, `last_backup_ago`, `advisories_unassessed` | For an administrator's key; `null` otherwise |
| `timezone`, `version` | The zone days were counted in; Davit's version |

`status` warns when no phone has synced for a day, the invitation mail
check fails, a backup is overdue (none for twice the backup interval), or
a security advisory has not been assessed; it is `bad` when the last
backup is over a week old.

Each event item: `title`, `calendar`, `all_day`, `start`, `end` (local,
`YYYY-MM-DDTHH:MM`), `label` ("09:00 · in 25 min", "Now · until 10:00",
"All day", "Tomorrow 10:00") and `line` (label and title together). Each
birthday item: `name`, `kind` (`birthday` or `anniversary`), `date`,
`years` (the age they turn, when the year is known), `in_days`, `label`
("Today", "Fri", "Fri 2 Jan") and `line`.

## Homepage

In `services.yaml`, with Homepage's `customapi` widget. Keep the key in
Homepage's own secrets (`HOMEPAGE_VAR_…` in its environment), not in the
file:

```yaml
- Apps:
    - Davit:
        icon: /icons/davit.svg
        href: https://contacts.example.org/
        description: Contacts and calendars
        widgets:
          - type: customapi
            url: https://contacts.example.org/api/dashboard
            refreshInterval: 60000
            headers:
              X-Api-Key: "{{HOMEPAGE_VAR_DAVIT_KEY}}"
            mappings:
              - field: contacts
                label: contacts
                format: number
              - field: events_today
                label: today
                format: number
              - field: birthdays_week
                label: birthdays
                format: number
              - field: status
                label: status
          - type: customapi
            url: https://contacts.example.org/api/dashboard/today?idle=Nothing%20today&clock=12
            refreshInterval: 60000
            headers:
              X-Api-Key: "{{HOMEPAGE_VAR_DAVIT_KEY}}"
            display: dynamic-list
            mappings:
              items: items
              name: title
              label: label
              limit: 5
```

Swap `/today` for `/upcoming` or `/birthdays` (with `name: name`) for the
other lists.
