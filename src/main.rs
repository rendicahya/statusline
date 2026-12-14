//! Claude Code status line: model, context usage, and rate limits.
//! Reads the status JSON from stdin and prints one line.

use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::time::{SystemTime, UNIX_EPOCH};

// Indexed by SYSTEMTIME.wDayOfWeek (0 = Sunday).
const HARI: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const BULAN: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct SysTime {
    year: u16,
    month: u16,
    dow: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    ms: u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn FileTimeToSystemTime(ft: *const u64, st: *mut SysTime) -> i32;
    fn SystemTimeToTzSpecificLocalTime(tz: *const u8, utc: *const SysTime, local: *mut SysTime) -> i32;
}

/// Unix seconds -> local wall-clock time (uses Windows' current time zone rules).
fn local_time(unix: i64) -> Option<SysTime> {
    let ft = (unix.checked_add(11_644_473_600)?).checked_mul(10_000_000)?;
    if ft < 0 {
        return None;
    }
    let ft = ft as u64;
    let (mut utc, mut local) = (SysTime::default(), SysTime::default());
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
        {
            return None;
        }
    }
    Some(local)
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}
const USAGE_KEYS: [&str; 3] = [
    "input_tokens",
    "cache_creation_input_tokens",
    "cache_read_input_tokens",
];

fn fmt(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1000 {
        format!("{:.1}k", n as f64 / 1000.0)
    } else {
        n.to_string()
    }
}

fn fmt_reset(ts: f64, with_day: bool) -> String {
    let Some(d) = local_time(ts as i64) else {
        return "?".into();
    };
    let same_day = local_time(now_secs() as i64)
        .is_some_and(|n| (n.year, n.month, n.day) == (d.year, d.month, d.day));
    if with_day && !same_day {
        format!(
            "{} {} {} {:02}:{:02}",
            HARI[(d.dow % 7) as usize],
            d.day,
            BULAN[(d.month.clamp(1, 12) - 1) as usize],
            d.hour,
            d.minute
        )
    } else {
        format!("{:02}:{:02}", d.hour, d.minute)
    }
}

fn fmt_left(ts: f64) -> String {
    let s = (ts - now_secs()) as i64;
    if s <= 0 {
        return "0m".into();
    }
    let (d, rem) = (s / 86400, s % 86400);
    let (h, m) = (rem / 3600, (rem % 3600) / 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{m}m")
    }
}

/// Compares usage with how much of the window has elapsed.
/// Percentage of the window that has elapsed.
fn elapsed_pct(reset: f64, window_secs: f64) -> f64 {
    let left = (reset - now_secs()).clamp(0.0, window_secs);
    (window_secs - left) / window_secs * 100.0
}

/// "used%/elapsed%", e.g. "40%/50%"; just "40%" if reset time is unknown.
fn usage_vs_time(used: f64, reset: Option<f64>, window_secs: f64) -> String {
    match reset {
        Some(r) => format!("{used:.0}%/{:.0}%", elapsed_pct(r, window_secs)),
        None => format!("{used:.0}%"),
    }
}

fn sum_usage(u: &Value) -> u64 {
    USAGE_KEYS
        .iter()
        .map(|k| u.get(*k).and_then(Value::as_u64).unwrap_or(0))
        .sum()
}

/// Fallback: last main-thread assistant usage in the transcript.
fn usage_from_transcript(path: &str) -> Option<u64> {
    let file = std::fs::File::open(path).ok()?;
    let lines: Vec<String> = BufReader::new(file).lines().map_while(Result::ok).collect();
    lines.iter().rev().find_map(|line| {
        let e: Value = serde_json::from_str(line).ok()?;
        let u = e.get("message")?.get("usage")?;
        let is_assistant = e.get("type").and_then(Value::as_str) == Some("assistant");
        let sidechain = e.get("isSidechain").and_then(Value::as_bool).unwrap_or(false);
        let non_empty = u.as_object().is_some_and(|o| !o.is_empty());
        (is_assistant && non_empty && !sidechain).then(|| sum_usage(u))
    })
}

fn main() {
    let mut input = String::new();
    let data: Value = match std::io::stdin()
        .read_to_string(&mut input)
        .ok()
        .and_then(|_| serde_json::from_str(&input).ok())
    {
        Some(v) => v,
        None => {
            println!("Context: ?");
            return;
        }
    };

    let mut parts: Vec<String> = Vec::new();

    let cwd = data["workspace"]["current_dir"]
        .as_str()
        .or_else(|| data["cwd"].as_str())
        .unwrap_or("");
    if !cwd.is_empty() {
        parts.push(cwd.to_string());
    }

    let model = data["model"]["display_name"].as_str().unwrap_or("");
    let effort = data["effort"]["level"].as_str();
    if !model.is_empty() {
        parts.push(match effort {
            Some(e) => format!("{model} ({e})"),
            None => model.to_string(),
        });
    }

    let cw = &data["context_window"];
    let size = cw["context_window_size"].as_u64().filter(|&s| s > 0);
    let mut used = cw["current_usage"].is_object().then(|| sum_usage(&cw["current_usage"]));
    if used.is_none() {
        used = data["transcript_path"].as_str().and_then(usage_from_transcript);
    }
    let size = size.unwrap_or(200_000);
    let used = used.unwrap_or(0);
    parts.push(format!(
        "Context: {} / {} ({:.0}%)",
        fmt(used),
        fmt(size),
        used as f64 * 100.0 / size as f64
    ));

    let rl = &data["rate_limits"];
    let fh = &rl["five_hour"];
    if let Some(p) = fh["used_percentage"].as_f64() {
        let reset = fh["resets_at"].as_f64().filter(|&r| r != 0.0);
        let mut s = format!("Session: {}", usage_vs_time(p, reset, 5.0 * 3600.0));
        if let Some(r) = reset {
            s += &format!(" (resets {}, {} left)", fmt_reset(r, false), fmt_left(r));
        }
        parts.push(s);
    }
    let sd = &rl["seven_day"];
    if let Some(p) = sd["used_percentage"].as_f64() {
        let reset = sd["resets_at"].as_f64().filter(|&r| r != 0.0);
        let mut s = format!("Week: {}", usage_vs_time(p, reset, 7.0 * 86400.0));
        if let Some(r) = reset {
            s += &format!(" (resets {})", fmt_reset(r, true));
        }
        parts.push(s);
    }

    println!("{}", parts.join(" | "));
}
