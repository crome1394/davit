# Syncing phones and apps

Davit is a standard CardDAV server. Every client needs three things, all
shown under **Settings → Phone sync**:

| | |
|---|---|
| Server address | `https://<your host>/dav/` |
| User name | Your Davit user name |
| Password | A **sync password**, not your account password |

## Sync passwords

Create one per device under **Settings → Phone sync → Create sync
password**. It is shown once.

Sync clients cannot perform two-step sign-in, so they never get your
account password. A sync password only works for syncing: it cannot sign in
to the web interface, change settings or read backups. Each device has its
own, with its last use shown, so a lost phone is one click to revoke.

## Android: DAVx5

1. In DAVx5 tap **+** and choose **Login with URL and user name**.
2. Enter the server address, your user name and the sync password.
3. Create the account, then tick the address book(s) under **CardDAV**.

DAVx5 asks for a **contact group method**. Choose **Groups are per-contact
categories**: each contact then carries its own labels, which is how Google
exports them, so imported labels appear as groups on the phone. Davit also
reads **Groups are separate vCards** and writes each label back the way it
found it, but labels from an import stay invisible to the phone in that
mode. Pick the method before the first sync; switching later makes DAVx5
rewrite its groups.

Contacts then appear in any contacts app on the phone.

Davit offers vCard 3.0 only, the version every sync app reads (Apple's
read nothing newer). DAVx5 learns this when it lists the server's address
books: after an upgrade from a version that also offered 4.0, open the
account in DAVx5 and choose **Refresh address book list** once. Contacts
that were saved as 4.0 before can be converted under **Merge and fix**.

## Calendars

The same DAVx5 account syncs calendars: tick the calendar under **CalDAV**
and events appear in the phone's calendar app (any app that shows the
phone's calendars; DAVx5 itself has no calendar view).

DAVx5 looks for calendars only when an account is added. An account added
before Davit had calendars shows no **CalDAV** tab, and refreshing does not
change that: remove the account in DAVx5, revoke its sync password here,
create a new one and add the account again. Contacts sync back from the
server, so nothing is lost.

- Every account starts with one calendar. More can be created from DAVx5
  (the **+** on the CalDAV tab), with a name and a colour.
- Events only. Davit declines task lists, so DAVx5 will not offer to
  create one.
- A deleted event waits in a trash on the server and a changed one keeps
  its earlier versions, as contacts do.

### Birthdays

Turn on **Settings → Notifications → Offer phones a Birthdays calendar**,
then in DAVx5 open the account, refresh its list of calendars and tick
**Birthdays**. The birthdays and anniversaries of your contacts then appear
in the phone's calendar app, with a reminder on the day (9:00 unless you
choose another time) and, if you like, one some days ahead. It is
read-only: change a date on the contact, and the calendar follows at the
next sync.

## Showing an app only some contacts (Android)

Android gives an app either all contacts on the phone or none; it cannot
be limited to one account. What does work is a second **profile** on the
phone, which has its own contacts, separate from the main one:

1. In Davit, add an account that will hold only the contacts the app may
   see (**Settings → Accounts**), sign in as it and import or create those
   contacts.
2. On the phone, create a separate profile: **Private space** on Android
   15 and later, or a work profile made with an app such as Shelter.
3. Inside that profile, install DAVx5 and the app (a messenger, say), and
   connect DAVx5 to the new Davit account with a sync password of its own.

The app in that profile now sees only that account's contacts, and the
main profile's contacts stay out of its reach. This depends on the phone:
profiles differ between Android versions and makers.

## Other clients

| Client | Where |
|---|---|
| Thunderbird | Address Book → New Address Book → Add CardDAV Address Book; user name and the address above |
| iOS / macOS | Settings → Contacts → Accounts → Add Account → Other → Add CardDAV Account; server is the host name |
| Anything else | The address above; discovery through `/.well-known/carddav` also works |

Davit was built and tested against the requests DAVx5 makes. Other clients
speak the same protocol and should work; they have had less testing.

## How changes travel

- An edit on the phone reaches Davit at the phone's next sync and shows in
  an open browser within a minute.
- An edit in the browser reaches the phone at its next sync (DAVx5 syncs on
  a schedule you choose; "Synchronize now" forces it).
- If the same contact changed in both places, the second to save is told
  the contact moved on. DAVx5 then fetches the server's version; the web
  editor asks you to reload. Nothing is silently overwritten, and the
  version that lost is in the contact's **History**.
- A contact deleted on the phone goes to Davit's **Trash** for 30 days.

## What survives a round trip

Davit stores each contact exactly as the client sent it and returns it
unchanged. Editing in the browser changes only the lines you edited; fields
Davit has no editor for (a phone's own extras) stay as they were and are
listed on the contact page under "other stored fields".

## Troubleshooting

| Symptom | Check |
|---|---|
| "401" or wrong password | Use a sync password. After several wrong tries Davit locks that address out for a while; wait, or restart the service to clear it |
| "403" on everything | `DAVIT_ALLOW_FROM` does not include your proxy; the log names the refused address |
| Certificate errors | The proxy's certificate; Davit itself does not do TLS |
| Labels missing on the phone | The address book must be ticked in DAVx5; sync once more after changing the group method |
| Nothing found at the address | Use the address ending in `/dav/` |

The **Security** tab lists recent sign-ins and refusals with the client's
address and app, which usually shows what a client is doing.
