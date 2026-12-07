//! 用量上限看的时钟：此刻几点，和某一刻所在的那一天、那一周、那个月从哪儿起、到哪儿止。
//!
//! **天、周、月按 core 所在机器的本地时区算**：用户说「每天 $5」，说的是他自己那一天，
//! 不是 UTC 那一天 —— 东八区的人早上八点之前花的钱，按 UTC 算会记到前一天去。
//!
//! 时钟可以换：测试要把时间拨到零点前一秒、拨过周一、拨过一号，还要让滚动窗口的等待
//! 跟着 tokio 的假时间走。

use jiff::{
    Span, Timestamp,
    tz::{Offset, TimeZone},
};
use tw_config::LimitPer;

pub trait Clock: Send + Sync + 'static {
    /// 此刻，Unix 毫秒
    fn now_ms(&self) -> i64;
    /// `at_ms` 所在的那一期（天、周、月）的开头和结尾，Unix 毫秒，结尾不含。分钟、小时
    /// 是滚动的，没有「那一期」：给的是以 `at_ms` 结尾的那一段
    fn period(&self, per: LimitPer, at_ms: i64) -> (i64, i64);
    /// 某一刻写给人看：`2026-10-06 00:00 +08:00`。带着时区，远程连上来的人也看得懂
    fn show(&self, at_ms: i64) -> String;
}

/// 系统时钟，本机时区。
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }
    fn period(&self, per: LimitPer, at_ms: i64) -> (i64, i64) {
        period_in(&TimeZone::system(), per, at_ms)
    }
    fn show(&self, at_ms: i64) -> String {
        show_in(&TimeZone::system(), at_ms)
    }
}

/// 测试用的时钟：固定的时区，时间从 `base_ms` 起跟着 tokio 的时钟走 —— 测试里
/// `tokio::time::pause` 之后 `advance` 多少，它就走多少，滚动窗口的等待也一起快进。
pub struct TestClock {
    zone: TimeZone,
    base_ms: i64,
    start: tokio::time::Instant,
}

impl TestClock {
    /// `offset_secs`：时区比 UTC 快多少秒（东八区是 `8 * 3600`）
    pub fn new(base_ms: i64, offset_secs: i32) -> Self {
        Self {
            zone: TimeZone::fixed(Offset::from_seconds(offset_secs).expect("a valid offset")),
            base_ms,
            start: tokio::time::Instant::now(),
        }
    }
}

impl Clock for TestClock {
    fn now_ms(&self) -> i64 {
        self.base_ms + self.start.elapsed().as_millis() as i64
    }
    fn period(&self, per: LimitPer, at_ms: i64) -> (i64, i64) {
        period_in(&self.zone, per, at_ms)
    }
    fn show(&self, at_ms: i64) -> String {
        show_in(&self.zone, at_ms)
    }
}

fn show_in(tz: &TimeZone, at_ms: i64) -> String {
    Timestamp::from_millisecond(at_ms)
        .map(|t| {
            t.to_zoned(tz.clone())
                .strftime("%Y-%m-%d %H:%M %:z")
                .to_string()
        })
        .unwrap_or_else(|_| at_ms.to_string())
}

/// Compute period boundaries consistently across deployments in UTC.
pub fn utc_period(per: LimitPer, at_ms: i64) -> (i64, i64) {
    period_in(&TimeZone::UTC, per, at_ms)
}

/// 某一刻所在的那一期，按时区 `tz`。周从周一开始。
pub(crate) fn period_in(tz: &TimeZone, per: LimitPer, at_ms: i64) -> (i64, i64) {
    if let Some(w) = per.rolling_ms() {
        return (at_ms.saturating_sub(w), at_ms);
    }
    calendar_period(tz, per, at_ms).unwrap_or((at_ms, at_ms.saturating_add(86_400_000)))
}

fn calendar_period(tz: &TimeZone, per: LimitPer, at_ms: i64) -> Option<(i64, i64)> {
    let date = Timestamp::from_millisecond(at_ms)
        .ok()?
        .to_zoned(tz.clone())
        .date();
    let (start, end) = match per {
        LimitPer::Week => {
            let monday = date
                .checked_sub(Span::new().days(date.weekday().to_monday_zero_offset()))
                .ok()?;
            (monday, monday.checked_add(Span::new().days(7)).ok()?)
        }
        LimitPer::Month => (date.first_of_month(), date.last_of_month().tomorrow().ok()?),
        _ => (date, date.tomorrow().ok()?),
    };
    // Jiff takes the first occurrence of an ambiguous midnight and
    // pushes a nonexistent midnight forward through the offset change.
    let midnight = |date: jiff::civil::Date| {
        Some(date.to_zoned(tz.clone()).ok()?.timestamp().as_millisecond())
    };
    Some((midnight(start)?, midnight(end)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-10-05 是周一。东八区的那一天从前一天 16:00 UTC 起
    #[test]
    fn a_day_a_week_and_a_month_start_at_local_midnight() {
        let tz = TimeZone::fixed(Offset::constant(8));
        let at = |s: &str| s.parse::<Timestamp>().unwrap().as_millisecond();
        // 周三中午
        let now = at("2026-10-07T12:00:00+08:00");
        assert_eq!(
            period_in(&tz, LimitPer::Day, now),
            (
                at("2026-10-07T00:00:00+08:00"),
                at("2026-10-08T00:00:00+08:00")
            )
        );
        assert_eq!(
            period_in(&tz, LimitPer::Week, now),
            (
                at("2026-10-05T00:00:00+08:00"),
                at("2026-10-12T00:00:00+08:00")
            ),
            "周从周一开始"
        );
        assert_eq!(
            period_in(&tz, LimitPer::Month, now),
            (
                at("2026-10-01T00:00:00+08:00"),
                at("2026-11-01T00:00:00+08:00")
            )
        );
        // 十二月的下一期在明年
        assert_eq!(
            period_in(&tz, LimitPer::Month, at("2026-12-31T23:59:59+08:00")).1,
            at("2027-01-01T00:00:00+08:00")
        );
        // UTC 已经是第二天了，本地还是这一天：按本地算
        assert_eq!(
            period_in(&tz, LimitPer::Day, at("2026-10-07T23:30:00+08:00")).0,
            at("2026-10-07T00:00:00+08:00")
        );
        // 周日还在这一周里
        assert_eq!(
            period_in(&tz, LimitPer::Week, at("2026-10-11T23:59:59+08:00")).0,
            at("2026-10-05T00:00:00+08:00")
        );
        // 滚动的：以此刻结尾的那一段
        assert_eq!(period_in(&tz, LimitPer::Minute, now), (now - 60_000, now));
    }

    #[test]
    fn a_day_uses_the_first_real_midnight_through_an_offset_change() {
        let zone = TimeZone::posix("CST5CDT,M3.2.0/0,M11.1.0/1").unwrap();
        let ms = |s: &str| s.parse::<Timestamp>().unwrap().as_millisecond();
        let spring = ms("2026-03-08T12:00:00-04:00");
        assert_eq!(
            period_in(&zone, LimitPer::Day, spring),
            (
                ms("2026-03-08T01:00:00-04:00"),
                ms("2026-03-09T00:00:00-04:00")
            )
        );

        let autumn = ms("2026-11-01T12:00:00-05:00");
        assert_eq!(
            period_in(&zone, LimitPer::Day, autumn),
            (
                ms("2026-11-01T00:00:00-04:00"),
                ms("2026-11-02T00:00:00-05:00")
            )
        );
    }

    #[test]
    fn a_moment_is_shown_with_its_offset() {
        let tz = TimeZone::fixed(Offset::constant(8));
        let ms = "2026-10-06T00:00:00+08:00"
            .parse::<Timestamp>()
            .unwrap()
            .as_millisecond();
        assert_eq!(show_in(&tz, ms), "2026-10-06 00:00 +08:00");
    }
}
