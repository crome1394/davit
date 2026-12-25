# Calendar feeds

A feed is a private `.ics` address where a program can read your calendars.
It is for programs that can be given an address and nothing else, such as
the calendar on a [Homepage](https://gethomepage.dev) dashboard. Phones do
not need one: they [sync](sync.md).

Make one under **Settings → Feeds → Create feed**. Davit shows the address
once; a lost one is revoked and replaced.

| | |
|---|---|
| **Calendars** | All of yours, later ones too, or the ones you choose. Calendars you subscribe to are not included: give the program their own address |
| **Birthdays** | Those of your contacts, if you like |
| **Detail** | Title, place and description, or only that you are busy |
| **Left out, always** | Guests and their addresses, reminders, attachments, web links, and anything other programs stored on the event. An event marked private shows as "Busy" |
| **Period** | From a year ago on |
| **Declined or cancelled** | Left out. A single cancelled day of a repeating event is marked as cancelled |
| **Revocable** | The list shows when and from where each feed was last read |

A description is passed on as written: if it names guests or holds a
meeting link, so does the feed.

## Keeping the address private

The address works like a password: anyone who has it, and can reach Davit,
can read the feed. It cannot change anything, sign in or sync.

- Use one feed per program, so one can be revoked without the others.
- Davit never writes the address to its log, but a reverse proxy that keeps
  an access log does. Leave `/feed/` out of it, or keep that log private.
- A program outside your network cannot read the feed unless Davit itself
  can be reached from there.
- Wrong addresses are counted like wrong passwords: five are free, then
  that client waits.

## Homepage

In `services.yaml`, with the `calendar` widget. Keep the address in
Homepage's own secrets (`HOMEPAGE_VAR_…` in its environment). Homepage
fetches the feed itself, so the address does not reach the browser; the
events do, for everyone who can open that page. When Davit cannot be
reached, Homepage writes the full address to its own log.

```yaml
- Calendar:
    - Calendar:
        widget:
          type: calendar
          view: monthly
          integrations:
            - type: ical
              url: "{{HOMEPAGE_VAR_DAVIT_FEED}}"
              name: Davit
              color: violet
```
