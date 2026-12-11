# Google account

`dmon account` connects your Google account to the desktop: the Hub's user card
and Google page, the calendar that opens from the clock, the launcher, and
notifications. Everything beyond read-only Calendar is an optional add-on:
Google's consent screen lets you untick any of them, and Dmon only uses what
you granted (`dmon account` lists the ones that are off).

| Add-on | Permission | Where it shows up |
| --- | --- | --- |
| Profile and calendar | `calendar.readonly` | Hub card, clock popup |
| Join next meeting (Meet, Zoom, Teams, Webex) | none extra | Hub chip and page, `dmon account join` |
| Free/busy status ("Free until 14:00 · Review") | none extra | Hub page, clock popup |
| Meeting reminders with a Join button | none extra | Notification N minutes before |
| Do Not Disturb during meetings | none extra | Automatic; undone after the meeting |
| Choose calendars, calendar colours | none extra | Hub page, clock popup dots |
| New events in plain words | `calendar.events` | Hub page, launcher `event: Lunch Fri 1pm` |
| Google Tasks | `tasks` | Hub page (click to complete), launcher `task: buy milk` |
| Contacts | `contacts.readonly` | Launcher search (Enter copies the address) |
| YouTube | `youtube.readonly` | Hub page: new uploads from your subscriptions |
| Google Photos | `photospicker.mediaitems.readonly` | Hub page / `dmon account photos`: pick photos, they become wallpapers |
| Drive | `drive.metadata.readonly` | Hub page and launcher: recent file names and links |
| Gmail | `gmail.metadata` | Unread count, new-mail notifications with sender and subject |

**Mail privacy:** `gmail.metadata` gives labels and message headers only. Dmon
shows the sender, subject and unread count and never receives message text or
attachments. **Drive:** names and links only, never file contents.

The sign-in is stored in the system keyring. What panels show is cached in
`~/.cache/dmon/account/` (private to you); settings are in
`~/.config/dmon/google.json`. The background watcher (`dmon account watch`,
started by the sway config) syncs every 10 minutes, checks mail every 2
minutes, and sends reminders.

## Commands

    dmon account                      status, free/busy, next events, what is off
    dmon account connect [file]       sign in or add add-ons (file: client JSON from Google)
    dmon account sync                 refresh now
    dmon account join                 open the running / next (15 min) meeting's video link
    dmon account tasks                list open tasks
    dmon account tasks add TEXT       add a task
    dmon account tasks done N         complete task N from the list
    dmon account event add TEXT       quick-add an event ("Lunch with Sam Friday 1pm")
    dmon account contacts [words]     search contacts
    dmon account mail                 unread count and latest senders/subjects
    dmon account youtube              new uploads from subscriptions
    dmon account drive [words]        recent Drive files
    dmon account photos               pick Google Photos as wallpapers
    dmon account calendars [show|hide NAME]
    dmon account settings [KEY VALUE] meeting_reminders, reminder_minutes, dnd_in_meetings, mail_notifications
    dmon account disconnect           revoke and delete everything stored

## Setup

    One-time setup (free, about 10 minutes), at https://console.cloud.google.com
      1. Create a project, for example "Dmon".
      2. APIs & Services > Library: enable "Google Calendar API", and for the
         add-ons you want: "Google Tasks API", "People API", "YouTube Data API v3",
         "Google Photos Picker API", "Google Drive API", "Gmail API".
      3. Google Auth Platform > Get started: name the app, choose audience "External".
      4. Google Auth Platform > Audience: "Publish app". (Left in testing,
         Google signs you out every 7 days.)
      5. Google Auth Platform > Clients > Create client > "Desktop app",
         then download its JSON file into ~/Downloads.
      6. Run:  dmon account connect
    Google warns that the app is unverified because it is your own: choose
    Advanced > Go to Dmon.

Already connected? Enable the extra APIs (step 2), then run `dmon account
connect` again and tick the add-ons. If an API is not enabled, `dmon account`
shows Google's message with the link to enable it; the other add-ons keep working.

Gmail metadata and Drive metadata are "restricted" permissions. For your own
OAuth client that is fine: you see the unverified-app warning once. If Google
refuses them for a published app, set the app back to Testing and add yourself
as a test user (sign-in then lasts 7 days).
