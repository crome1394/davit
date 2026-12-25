# Using the web interface

## The list

Contacts are listed alphabetically, starred ones first. Click a contact to
open it. The search box filters as you type: names, companies, emails,
phone numbers (with or without spaces), addresses, notes and labels.

Hover a row for quick actions (star, edit, more). Click a contact's picture
(or Ctrl-click the row) to select it. Shift-click another row to give every
row in between the same state: it selects the range, or deselects it if
that row was already selected. With the keyboard, **x** selects the row
under the cursor and **Shift+J/K** or **Shift+↓/↑** extends the selection.
With contacts selected, the bar
at the top applies labels, merges, stars, exports, moves or deletes them
all.

The **Labels** button above the list filters it by label: tick one or
more, and choose whether a contact needs any of them or all of them;
**No label** finds contacts without one. **Filter** adds a condition on
any field: a name part, email, phone, company, job title, department,
any part of an address, birthday or other dates, website, chat, related
people, custom fields, notes, starred or photo. A condition is
*contains*, *doesn't contain*, *is*, *starts with*, *is empty* or *isn't
empty*. Case and accents don't matter, phone numbers compare by their
digits, and dates also match by month name ("december"). Each condition
shows as a chip: click it to change it, × to remove it. A contact must
pass every condition (and the labels filter). Filters stay while you
open contacts and come back, until you clear them or close the tab. To
keep them for next time, tick **Keep filters next time** in the Labels
menu or click the pin beside the filters: they are then saved with your
account, so they are there when you open Davit again, in any browser,
until you clear them or click the pin again.

The list's ⋮ menu chooses sorting by first or last name. **Choose
columns…** (also the button at the right end of the column headings)
picks what the list shows beside each name and in what order: email,
phone, job title and company, labels, and also all emails or phones,
company, job title, department, nickname, birthday, address, city,
country, website, related person, notes and when the contact last
changed. The choice is kept with your account. Narrower windows show the
first three, then the first two. The strip of
letters down the right edge jumps to that letter; **#** is for names that
start with a digit or symbol.

## A contact's page

Clicking a contact opens its page: every field Davit can edit, grouped as
contact details, name, work, personal and more, with a dash for the ones
that are empty, so it is plain what is missing. **Hide empty fields** in
the ⋮ menu shows only what is filled in (the choice is kept with your
account). The map button after an address opens it in Google Maps in a
new tab; the address is sent to Google only when you click it.

Double-click a value (or click its pencil) to change it right there: the
field turns into the editor's inputs. **Enter** or clicking elsewhere
saves, **Esc** puts it back; notes save with **Ctrl+Enter**. Double-click
an empty field to fill it in, and use **+** beside a phone, email or
other list to add another. Clearing an entry removes it. A single click on
an email address, phone number or website still opens it. If a phone
changed the contact since the page was loaded, Davit says so, shows the
current version and saves nothing.

The arrows at the top go to the previous and next contact in the list you
came from (a search, a label or the whole list), with **J/K** or **←/→**
from the keyboard. They are handy for going through several contacts in
a row; an open field is saved on the way. Back returns to the list, at
the last contact you looked at.

## Editing

**Create contact** or **Edit** opens the editor. Add as many phones,
emails, addresses, dates, websites, related people, chat addresses and
custom fields as you need. Each has a label (Home, Work, …) or **Custom…**
for your own. The arrow beside the name shows prefix, middle name, suffix,
nickname and phonetic names. A birthday may leave the year out.

Click the picture to add a photo, paste one (Ctrl+V, copied from another app
or a web page) or drop an image file on it. It is cropped square and scaled
down.

Save with the button or Ctrl+Enter. If the contact was changed on a phone
while you were editing, Davit tells you instead of overwriting it.

Saving or cancelling goes back to where the editor was opened from: the
contact's page, or the list. Back from there returns to the list, scrolled
to the same place with the contact you opened highlighted.

## Labels

Labels group contacts ("Family", "Work"); a contact can have several. Create
them with **+** in the sidebar, apply them from a contact's page, the
editor, or the selection bar. Rename or delete a label from its ⋮ in the
sidebar; deleting a label never deletes contacts. Labels sync to phones as
groups.

With several contacts selected, the label button opens a list of labels:
a tick means all of them have it, a dash means some do. Click a label to
give it to all of them, click again to take it from all of them (and once
more to leave it as it was), type a new one to create it, then **Apply**.

## Merge and fix

Lists contacts that look like one person entered twice: the same name, or
similar names with a shared email address or phone number. Two people who
only share a number (a household, an office) are not suggested.
**Merge** folds them into one: every phone, email, address and note is
kept, the first contact keeps its name and photo, and the extra copies go
to the trash. **Dismiss** hides a suggestion on this device.

The same page offers **Download photos** when contacts hold their photo
only as a web link. A Google export does this for most photos: phones
fetch the link, but the web interface shows no picture and the photo is
gone if the link dies. Downloading stores each picture inside its contact;
phones receive the change on their next sync. A link that cannot be
fetched is listed with the reason.

It offers **Clean up** when contacts hold invisible junk characters
(control codes from old software, stray zero-width spaces), which show
nothing but can stop a search finding a contact.

It also offers **Convert** when contacts are stored in the newer vCard
4.0 format, which Apple devices cannot read. Only the way a few details
are written changes (photo, dates); History keeps the version before.

## Trash and history

Deleted contacts go to the **Trash** for 30 days, whether deleted here or
on a phone, and can be restored from there. Right after deleting, **Undo**
in the message at the bottom does the same.

A contact's ⋮ → **History** lists its earlier versions with what changed
them (the web UI, a sync app, an import). Restoring one makes it current.

## Import and export

**Import** takes vCard (`.vcf`) files, versions 2.1, 3.0 and 4.0. From
Google Contacts choose *Export → vCard (for iOS Contacts)*. Importing the
same file twice updates contacts rather than duplicating them. Contacts
that cannot be read are listed; the rest are imported.

**Export** downloads the whole address book; a selection, a label or a
single contact can be exported from their own menus. A contact's
**Show QR code** lets another phone add it with its camera.

## Calendar

**Calendar** at the top switches between your contacts and your calendars.
Choose **Day**, **Week**, **Month** or **Schedule** at the top right, or
press `d`, `w`, `m` or `a`; `t` goes to today, `j` and `k` forward and back.

- **Creating:** click an empty hour (or drag down over several), type a
  title and press Enter. **More options** or the **Create** button opens
  the full editor: times and time zone, all day, repeating, place, a web
  link, notifications, which calendar, busy or free, and a description.
- **Changing:** click an event for its card, then the pencil. Drag an event
  to move it; drag its bottom edge to make it longer or shorter. For a
  repeating event Davit asks whether the change is for this event, this
  and the following ones, or all of them, as phones do.
- **Right-click** an event for a quick menu: answer an invitation (yes, no,
  maybe), pick a colour, edit or delete.
- **Repeating:** the usual choices (daily, weekly on a day, every weekday,
  monthly on a date or on, say, the second Tuesday, yearly) or **Custom**.
  A rule made elsewhere that the form cannot show is kept exactly as it is.
- **Calendars:** the sidebar lists them; untick one to hide it. Its ⋮ menu
  has its colour and name, import, export, its trash and deleting it.
- **Colours:** an event takes its calendar's colour unless you pick its own
  with the round button beside the calendar in the editor. Phones show the
  event's colour too.
- **Settings → Calendar:** the day the week starts on, the length of a new
  event, whether event cards show pictures, and your **working hours**:
  the hours and weekdays outside them are shaded in the day and week views
  (events can still go anywhere).
- **Subscribed calendars:** the **+** beside **Other calendars** takes the
  address of any calendar published on the web (`.ics` or `webcal://`):
  for a Google calendar, its settings → Integrate calendar → Secret address
  in iCal format; Outlook and iCloud can publish one too. Davit shows its
  events, read-only, and checks for changes on the schedule you pick. Open
  an event and choose the copy button to make your own copy of it.
- **Birthdays and anniversaries** of your contacts appear by themselves,
  under **Other**. Open one for a link to the contact. Phones can have them
  too: see [Birthdays](sync.md#birthdays).
- **Importing from Google:** Google Calendar → Settings → Import & export →
  Export, unzip the download, then a calendar's ⋮ → **Import events** with
  one of the `.ics` files. Importing twice changes nothing.

### Notifications

Phones show an event's notifications through their calendar app. On a
computer, keep Davit open in a tab: **Settings → Notifications → Allow
notifications in this browser**, and reminders appear as system
notifications (with a soft chime, if you like). Birthdays and anniversaries
from your contacts can remind you on the day at a time you choose. The same
page sets what a new event's notification is, for timed and for all-day
events. Browsers allow notifications only on an HTTPS address.

### Invitations

Set up your address once under **Settings → Invitations**: choose your
provider (Gmail, iCloud, Yahoo, Fastmail, Outlook.com, or **Other** with its
SMTP and IMAP settings), and paste an **app password** made for Davit at your
provider. **Send a test** checks both directions.

- **Inviting:** add guests in the editor by name or address; suggestions
  come from your contacts as you type. You are listed first as the
  organiser. Your own other addresses can be guests too, so the event shows
  up in your other calendars; only the address invitations come from
  cannot. When you save, Davit asks, as Google Calendar does: new guests
  get an invitation, guests taken off a cancellation, and the others an
  update only if the event itself changed. Deleting sends a cancellation.
- **Answers:** with an incoming server set, Davit reads new messages every
  ten minutes (without marking them read) and records each guest's answer.
  The event's card shows who is going.
- **Invitations to you** arrive in your calendar (choose which) with Yes,
  No and Maybe on the card and in the right-click menu; answering emails
  the organiser. Cancellations strike the event through.

Davit acts only on calendar messages, only from the guest a reply names or
from the organiser, and ignores any your provider marked as forged.

Events about birthdays, anniversaries, flights, trips, meals, workouts,
appointments and parties get a small animated picture on their card, chosen
from the title. Anyone whose system asks for reduced motion sees it still.

## Your own contact

A contact's ⋮ → **This is me**, or **Settings → Account → Your own
contact**, marks the contact that is you. Its photo becomes your picture in
the corner; change the photo on the contact to change the picture. Nothing
else is linked: the contact is not edited, and your user name, display name
and password stay as they are. If the contact is deleted the mark simply
lapses.

## Accounts (administrators)

**Settings → Accounts** lists everyone with an account and lets the
administrator (the first account) add one, set a new password for someone
who is locked out, turn off their two-step sign-in, or delete an account.
Each change asks for the administrator's own password. Deleting removes
the account's contacts, trash and history for good; a backup is written
first and is the only way back.

Accounts are separate: an administrator cannot see another account's
contacts in the web interface. Backups, however, hold every account. To
give another account a copy of some contacts, export them and import the
file while signed in as that account.

The same can be done on the server with `davit user add|passwd|reset-2fa`.

## Settings

Settings are grouped down the left: **General** (account, appearance,
security, phone sync) is shared by contacts and calendar; **Contacts** and
**Calendar** hold each app's own; **Administration** is for the
administrator. The gear in the top bar opens the group of the app you are
in. The colour theme (seven, each light and dark) is under **Appearance**,
with **Start page**: whether Davit opens on contacts or the calendar when
you go to its address (a link to a particular page still opens that
page).

## Server (administrators)

**Settings → Server** shows how full the server is: disk, memory, the
largest address book measured against the memory one sync answer needs,
and the largest contact against its upload limit. A bar turns amber at 70%
and red at 90% and then says what to do.

Below that are the libraries Davit is built from and any publicly known
problems in them, each with whether it affects Davit. The list is read
when a version is built (`deploy/push.sh` runs `cargo audit` if it is
installed), so it is as fresh as the last deploy.

## Address books

Most people need one. More can be added under **Settings → Address books**;
each syncs separately. Select contacts and choose **Move** to move them.

## Keyboard

| Key | |
|---|---|
| `/` | Search |
| `c` | Create contact |
| `j` / `k` | Next / previous contact (in the list, and on a contact's page) |
| `←` / `→` | Previous / next contact, on a contact's page |
| `Enter` | Open |
| `x` | Select |
| `Shift+x`, `Shift+j` / `Shift+k` | Select a range |
| `s` | Star |
| `e` | Edit |
| `#` | Delete |
| `Esc` | Back, or clear selection |
| `?` | Show this list |
