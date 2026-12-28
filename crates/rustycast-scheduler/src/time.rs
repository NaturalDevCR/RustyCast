use jiff::civil::{Date, DateTime, Time};
use jiff::{Span, Timestamp, ToSpan, tz::TimeZone};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

/// Minutes since midnight, written as `HH:MM`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, utoipa::ToSchema)]
#[schema(value_type = String, example = "18:30")]
pub struct TimeOfDay(u16);

impl TimeOfDay {
    pub fn new(hour: u16, minute: u16) -> Option<Self> {
        (hour < 24 && minute < 60).then_some(Self(hour * 60 + minute))
    }

    fn time(self) -> Time {
        Time::constant((self.0 / 60) as i8, (self.0 % 60) as i8, 0, 0)
    }
}

impl Serialize for TimeOfDay {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(&format_args!("{:02}:{:02}", self.0 / 60, self.0 % 60))
    }
}

impl<'de> Deserialize<'de> for TimeOfDay {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        let parsed =
            text.split_once(':').and_then(|(h, m)| Self::new(h.parse().ok()?, m.parse().ok()?));
        parsed.ok_or_else(|| de::Error::custom(format!("`{text}` is not a time like 18:30")))
    }
}

/// A period that repeats on certain days. It may cross midnight, and then belongs to the day on
/// which it starts. Equal times mean 24 hours.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Window {
    /// From 1 (Monday) to 7 (Sunday). Empty means every day.
    #[serde(default)]
    pub days: Vec<u8>,
    pub from: TimeOfDay,
    pub to: TimeOfDay,
    /// First day on which this applies, for seasonal programming.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, format = Date)]
    pub first_date: Option<Date>,
    /// Last day on which this applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, format = Date)]
    pub last_date: Option<Date>,
}

impl Window {
    pub fn validate(&self) -> Result<(), String> {
        if self.days.iter().any(|d| !(1..=7).contains(d)) {
            return Err("days go from 1 (Monday) to 7 (Sunday)".into());
        }
        if self.first_date.zip(self.last_date).is_some_and(|(a, b)| a > b) {
            return Err("the last date is before the first date".into());
        }
        Ok(())
    }

    fn starts_on(&self, date: Date) -> bool {
        (self.days.is_empty() || self.days.contains(&(date.weekday().to_monday_one_offset() as u8)))
            && self.first_date.is_none_or(|d| date >= d)
            && self.last_date.is_none_or(|d| date <= d)
    }

    pub(crate) fn duration_minutes(&self) -> u16 {
        (self.to.0 + 1440 - self.from.0 - 1) % 1440 + 1
    }

    /// When the period containing `now` began, in local time.
    pub(crate) fn active_since(&self, now: DateTime) -> Option<DateTime> {
        let minutes = self.duration_minutes();
        // Today's period, or yesterday's if it lasts past midnight.
        [Some(now.date()), now.date().yesterday().ok()].into_iter().flatten().find_map(|date| {
            let start = date.to_datetime(self.from.time());
            let end = start.checked_add(Span::new().minutes(minutes)).ok()?;
            (self.starts_on(date) && now >= start && now < end).then_some(start)
        })
    }
}

/// The latest start among the active windows. No windows at all means "always".
pub(crate) fn active_since(windows: &[Window], now: DateTime) -> Option<DateTime> {
    if windows.is_empty() {
        return Some(DateTime::MIN);
    }
    windows.iter().filter_map(|w| w.active_since(now)).max()
}

/// Whether one of the windows is open at the moment. An empty list means always.
pub fn is_active(windows: &[Window], now: Timestamp, tz: &TimeZone) -> bool {
    active_since(windows, local(now, tz)).is_some()
}

pub(crate) fn local(now: Timestamp, tz: &TimeZone) -> DateTime {
    tz.to_datetime(now)
}

/// The most recent moment with this minute of the hour, in local time.
pub(crate) fn latest_slot(minute: u8, now: DateTime) -> DateTime {
    let slot = now.date().at(now.hour(), minute.min(59) as i8, 0, 0);
    if slot <= now { slot } else { slot.checked_sub(1.hour()).unwrap_or(slot) }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn window(days: &[u8], from: &str, to: &str) -> Window {
        let json = format!(r#"{{"days":{days:?},"from":"{from}","to":"{to}"}}"#);
        serde_json::from_str(&json).unwrap()
    }

    #[test]
    fn windows_cross_midnight() {
        // Friday (2026-12-25) night.
        let w = window(&[5], "22:00", "03:00");
        assert!(w.active_since(date(2026, 12, 25).at(21, 59, 0, 0)).is_none());
        let start = date(2026, 12, 25).at(22, 0, 0, 0);
        assert_eq!(w.active_since(date(2026, 12, 25).at(23, 0, 0, 0)), Some(start));
        assert_eq!(w.active_since(date(2026, 12, 26).at(2, 59, 0, 0)), Some(start));
        assert!(w.active_since(date(2026, 12, 26).at(3, 0, 0, 0)).is_none());
        assert!(w.active_since(date(2026, 12, 25).at(1, 0, 0, 0)).is_none(), "Thursday night");
    }

    #[test]
    fn equal_times_are_a_whole_day() {
        let w = window(&[1], "00:00", "00:00");
        assert!(w.active_since(date(2026, 12, 28).at(23, 59, 59, 0)).is_some());
        assert!(w.active_since(date(2026, 12, 29).at(0, 0, 0, 0)).is_none());
    }

    #[test]
    fn dates_limit_a_season() {
        let mut w = window(&[], "08:00", "20:00");
        w.first_date = Some(date(2026, 12, 1));
        w.last_date = Some(date(2026, 12, 25));
        assert!(w.active_since(date(2026, 12, 25).at(12, 0, 0, 0)).is_some());
        assert!(w.active_since(date(2026, 12, 26).at(12, 0, 0, 0)).is_none());
        assert!(serde_json::from_str::<TimeOfDay>("\"24:00\"").is_err());
        assert!(window(&[8], "01:00", "02:00").validate().is_err());
    }

    #[test]
    fn slots() {
        let now = date(2026, 12, 26).at(10, 5, 0, 0);
        assert_eq!(latest_slot(0, now), date(2026, 12, 26).at(10, 0, 0, 0));
        assert_eq!(latest_slot(30, now), date(2026, 12, 26).at(9, 30, 0, 0));
    }
}
