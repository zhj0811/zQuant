use chrono::{Datelike, DateTime, Days, NaiveTime, TimeZone, Timelike, Weekday};
use chrono_tz::{Asia::Shanghai, Tz};

/// 当前北京时间
pub fn shanghai_now() -> DateTime<Tz> {
    chrono::Utc::now().with_timezone(&Shanghai)
}

/// 下一个指定时间的秒级时间戳。
pub fn next_day_timestamp(hour: u32, minute: u32) -> i64 {
    let now = shanghai_now();
    let clock = NaiveTime::from_hms_opt(hour, minute, 0).expect("时刻非法");
    let naive = now.date_naive().and_time(clock);
    let today = Shanghai.from_local_datetime(&naive).single().expect("日期非法");
    if now > today {
        today.checked_add_days(Days::new(1)).expect("日期溢出").timestamp()
    } else {
        today.timestamp()
    }
}


fn in_minutes_range(minutes: u32, start_hm:(u32, u32), end_hm:(u32, u32)) -> bool {
    let start = start_hm.0 * 60 + start_hm.1;
    let end = end_hm.0 * 60 + end_hm.1;
    minutes >= start && minutes <= end  
}

pub fn is_trading_time(target: Option<DateTime<Tz>>) -> bool {
    let now = target.unwrap_or_else(|| chrono::Utc::now().with_timezone(&Shanghai));

    if matches!(now.weekday(), Weekday::Sat | Weekday::Sun) {
        return false;
    }

    //判断北京时间时段（09:30-11:30, 13:00-15:00）
    let mins = now.hour() * 60 + now.minute();
    in_minutes_range(mins, (9, 15), (11, 30)) || in_minutes_range(mins, (13, 0), (15, 0))
}