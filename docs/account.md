# Google account

`dmon account` shows your Google photo, name, email and calendar on the desktop:
the user card and header of Dmon Hub, and the calendar that opens from the clock.

Access is read-only (`openid email profile calendar.readonly`). No mail
permission is requested. The sign-in is stored in the system keyring; the
profile and events are cached in `~/.cache/dmon/account/` (private to you).
Data refreshes when the hub or calendar opens and is older than 10 minutes.

## Commands

    dmon account                 status and next events
    dmon account connect [file]  sign in (file: the client JSON from Google)
    dmon account sync            refresh now
    dmon account disconnect      revoke and delete everything stored

## Setup

    One-time setup (free, about 10 minutes), at https://console.cloud.google.com
      1. Create a project, for example "Dmon".
      2. APIs & Services > Library: enable "Google Calendar API".
      3. Google Auth Platform > Get started: name the app, choose audience "External".
      4. Google Auth Platform > Audience: "Publish app". (Left in testing,
         Google signs you out every 7 days.)
      5. Google Auth Platform > Clients > Create client > "Desktop app",
         then download its JSON file into ~/Downloads.
      6. Run:  dmon account connect
    Google warns that the app is unverified because it is your own: choose
    Advanced > Go to Dmon.
