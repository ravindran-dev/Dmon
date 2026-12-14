# Dmon Clock

Dmon Clock is a Rust and GTK 3 desktop app. It follows the active Dmon theme and displays the local time and UTC. The Alarms page supports one-time and daily alarms, with a five-minute snooze. The stopwatch records laps, and the countdown timer has editable hours, minutes, and seconds.

## Build and run

From the repository root, with GTK 3 development files and a Rust toolchain that supports edition 2024:

```sh
cargo run --locked --release --manifest-path rust/dmon-clock/Cargo.toml
```

The Dmon split package installs the app as `dmon-clock` and adds it to the application menu.

## Alarms and timers

Open Dmon Clock once in your desktop session to start checking alarms. Closing the window leaves the app running. Quit from the app menu or press Ctrl+Q to stop it. Alarms are saved in `$XDG_DATA_HOME/dmon-clock/alarms.json` and loaded the next time you open the app. Stopwatch and countdown state last for the current app session.

Alerts use the desktop notification service and play the Dmon notification sound through `paplay`.

The navigation rail provides Clock, Alarms, Timer, Stopwatch, World Clock and Settings. Use Alt+1 through Alt+6 to switch pages. The fullscreen control opens desk-clock mode and Escape returns to the workspace. Clock preferences and IANA city selections are saved under the XDG configuration directory. Set a weather location in Settings to enable requests to wttr.in.

Alarms ring when the application is running in your graphical session. Suspend pauses delivery until resume. A powered-off computer cannot ring. Countdown elapsed time includes system suspend. Always-on-top behaviour depends on compositor support.
