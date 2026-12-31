use chrono::{DateTime, Datelike, Days, Local, NaiveTime, TimeDelta, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub fn config_home() -> PathBuf {
    gtk::glib::user_config_dir()
}

pub fn alarm_path() -> PathBuf {
    gtk::glib::user_data_dir().join("dmon-clock/alarms.json")
}

pub fn status_path() -> PathBuf {
    gtk::glib::user_runtime_dir().join("dmon-clock.json")
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimerStatus {
    pub total: u64,
    pub until: u64,
    pub running: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AlarmStatus {
    pub id: u64,
    pub at: u64,
    pub label: String,
    pub time_text: String,
    pub snoozed: bool,
    pub count: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClockStatus {
    pub timer: Option<TimerStatus>,
    pub alarm: Option<AlarmStatus>,
}

pub fn write_status(path: &Path, json: &str) -> io::Result<()> {
    let dir = path.parent().expect("status has a runtime directory");
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(json.as_bytes())?;
    file.persist(path)?;
    Ok(())
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Alarm {
    pub id: u64,
    pub time: NaiveTime,
    pub label: String,
    pub daily: bool,
    #[serde(default)]
    pub weekdays: u8,
    #[serde(default = "default_snooze")]
    pub snooze_minutes: u8,
    #[serde(default = "default_volume")]
    pub volume: u8,
    #[serde(default)]
    pub sound: String,
    pub next: Option<DateTime<Utc>>,
    pub snoozed_until: Option<DateTime<Utc>>,
}

fn default_snooze() -> u8 {
    5
}
fn default_volume() -> u8 {
    100
}
impl Alarm {
    pub fn set_enabled(&mut self, enabled: bool, now: DateTime<Utc>) {
        self.next = enabled.then(|| next_alarm(self.time, now, &Local, self.weekdays));
        self.snoozed_until = None;
    }

    pub fn enabled(&self) -> bool {
        self.next.is_some() || self.snoozed_until.is_some()
    }

    pub fn take_due(&mut self, now: DateTime<Utc>) -> bool {
        let due = self.next.is_some_and(|next| next <= now);
        let snoozed = self.snoozed_until.is_some_and(|next| next <= now);
        if due {
            self.next = (self.daily || self.weekdays != 0)
                .then(|| next_alarm(self.time, now, &Local, self.weekdays));
        }
        if due || snoozed {
            self.snoozed_until = None;
        }
        due || snoozed
    }

    pub fn snooze(&mut self, now: DateTime<Utc>) {
        self.snoozed_until =
            Some(now + TimeDelta::minutes(i64::from(self.snooze_minutes.clamp(1, 60))));
    }
}

fn next_alarm<T: TimeZone>(
    time: NaiveTime,
    now: DateTime<Utc>,
    zone: &T,
    weekdays: u8,
) -> DateTime<Utc> {
    let today = now.with_timezone(zone).date_naive();
    for day in 0..=14 {
        let date = today.checked_add_days(Days::new(day)).expect("valid date");
        if weekdays & 127 != 0 && weekdays & (1 << date.weekday().num_days_from_monday()) == 0 {
            continue;
        }
        let mut local = date.and_time(time);
        loop {
            let resolved = zone.from_local_datetime(&local);
            if let Some(first) = resolved.earliest() {
                // Ring once on a fall-back day. Move a missing spring-forward time to the first valid minute.
                let first = first.to_utc();
                if first > now {
                    return first;
                }
                break;
            }
            local += TimeDelta::minutes(1);
            if local.date() != date {
                break;
            }
        }
    }
    unreachable!("a local alarm time must occur within the next two days")
}

pub fn load_alarms(path: &Path) -> io::Result<Vec<Alarm>> {
    match File::open(path) {
        Ok(file) => Ok(serde_json::from_reader(BufReader::new(file))?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

pub fn save_alarms(path: &Path, alarms: &[Alarm]) -> io::Result<()> {
    let dir = path.parent().expect("alarms have a data directory");
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(&mut file, alarms)?;
    file.write_all(b"\n")?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

#[derive(Default)]
pub struct Stopwatch {
    elapsed: Duration,
    started: Option<Instant>,
    pub laps: Vec<Duration>,
}

impl Stopwatch {
    pub fn running(&self) -> bool {
        self.started.is_some()
    }

    pub fn elapsed(&self, now: Instant) -> Duration {
        self.elapsed + self.started.map_or(Duration::ZERO, |start| now - start)
    }

    pub fn toggle(&mut self, now: Instant) {
        if let Some(start) = self.started.take() {
            self.elapsed += now - start;
        } else {
            self.started = Some(now);
        }
    }

    pub fn lap(&mut self, now: Instant) {
        if self.running() {
            self.laps.push(self.elapsed(now));
        }
    }
}

// Boottime advances across suspend without following wall-clock changes.
pub fn countdown_now() -> Duration {
    let stamp = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
    Duration::new(stamp.tv_sec as u64, stamp.tv_nsec as u32)
}

pub struct Timer {
    duration: Duration,
    remaining: Duration,
    deadline: Option<Duration>,
}

impl Default for Timer {
    fn default() -> Self {
        Self::new(Duration::from_secs(5 * 60))
    }
}

impl Timer {
    pub fn new(duration: Duration) -> Self {
        Self {
            duration,
            remaining: duration,
            deadline: None,
        }
    }

    pub fn running(&self) -> bool {
        self.deadline.is_some()
    }

    pub fn duration(&self) -> Duration {
        self.duration
    }

    pub fn remaining(&self, now: Duration) -> Duration {
        self.deadline
            .map_or(self.remaining, |deadline| deadline.saturating_sub(now))
    }

    pub fn toggle(&mut self, now: Duration) {
        if self.running() {
            self.remaining = self.remaining(now);
            self.deadline = None;
        } else if !self.remaining.is_zero() {
            self.deadline = Some(now + self.remaining);
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new(self.duration);
    }

    pub fn add_seconds(&mut self, seconds: u64) {
        let extra = Duration::from_secs(seconds);
        self.duration = self.duration.saturating_add(extra);
        if let Some(deadline) = self.deadline.as_mut() {
            *deadline = deadline.saturating_add(extra);
        } else {
            self.remaining = self.remaining.saturating_add(extra);
        }
    }

    pub fn take_due(&mut self, now: Duration) -> bool {
        if self.deadline.is_some_and(|deadline| deadline <= now) {
            self.remaining = Duration::ZERO;
            self.deadline = None;
            return true;
        }
        false
    }

    pub fn progress(&self, now: Duration) -> f64 {
        if self.duration.is_zero() {
            return 0.0;
        }
        (self.remaining(now).as_secs_f64() / self.duration.as_secs_f64()).clamp(0.0, 1.0)
    }
}

pub fn hms(seconds: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

pub fn stopwatch_text(elapsed: Duration) -> String {
    format!(
        "{}.{:02}",
        hms(elapsed.as_secs()),
        elapsed.subsec_millis() / 10
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weekly_alarm_uses_selected_weekday_across_dst() {
        let now = Utc.with_ymd_and_hms(2026, 3, 6, 16, 0, 0).unwrap();
        let time = NaiveTime::from_hms_opt(7, 30, 0).unwrap();
        assert_eq!(
            next_alarm(time, now, &chrono_tz::America::New_York, 1),
            Utc.with_ymd_and_hms(2026, 3, 9, 11, 30, 0).unwrap()
        );
    }

    #[test]
    fn alarms_use_the_next_local_occurrence() {
        let zone = chrono::FixedOffset::east_opt(5 * 3600 + 30 * 60).unwrap();
        let now = Utc.with_ymd_and_hms(2026, 12, 13, 2, 0, 0).unwrap();
        let earlier = NaiveTime::from_hms_opt(7, 0, 0).unwrap();
        let later = NaiveTime::from_hms_opt(8, 0, 0).unwrap();
        assert_eq!(
            next_alarm(earlier, now, &zone, 0),
            Utc.with_ymd_and_hms(2026, 12, 14, 1, 30, 0).unwrap()
        );
        assert_eq!(
            next_alarm(later, now, &zone, 0),
            Utc.with_ymd_and_hms(2026, 12, 13, 2, 30, 0).unwrap()
        );
    }

    #[test]
    fn one_shot_alarm_snoozes_and_survives_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("alarms.json");
        let now = Utc::now();
        let mut alarm = Alarm {
            id: 1,
            time: NaiveTime::from_hms_opt(7, 30, 0).unwrap(),
            label: "Wake up".into(),
            daily: false,
            weekdays: 0,
            volume: 100,
            snooze_minutes: 5,
            sound: String::new(),
            next: Some(now),
            snoozed_until: None,
        };
        assert!(alarm.take_due(now));
        assert!(!alarm.take_due(now));
        assert!(!alarm.enabled());
        alarm.snooze(now);
        save_alarms(&path, &[alarm]).unwrap();
        let mut reloaded = load_alarms(&path).unwrap().remove(0);
        assert_eq!(reloaded.label, "Wake up");
        assert!(!reloaded.take_due(now));
        assert!(reloaded.take_due(now + TimeDelta::minutes(5)));
        assert!(!reloaded.enabled());
    }

    #[test]
    fn stopwatch_pause_does_not_count_idle_time() {
        let start = Instant::now();
        let mut watch = Stopwatch::default();
        watch.toggle(start);
        watch.lap(start + Duration::from_secs(2));
        watch.toggle(start + Duration::from_secs(3));
        watch.toggle(start + Duration::from_secs(8));
        assert_eq!(watch.laps, [Duration::from_secs(2)]);
        assert_eq!(
            watch.elapsed(start + Duration::from_secs(9)),
            Duration::from_secs(4)
        );
    }

    #[test]
    fn timer_pause_resume_and_expiration() {
        let start = Duration::from_secs(50);
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut timer = Timer::new(Duration::from_secs(5));
        timer.toggle(start);
        timer.toggle(at(2));
        assert_eq!(timer.remaining(at(8)), Duration::from_secs(3));
        timer.toggle(at(8));
        assert!(!timer.take_due(at(10)));
        assert!(timer.take_due(at(11)));
        assert!(!timer.take_due(at(12)));
        assert!(timer.remaining(at(12)).is_zero());
        timer.reset();
        assert_eq!(timer.remaining(at(12)), Duration::from_secs(5));
    }
}
