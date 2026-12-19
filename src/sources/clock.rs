//! Uhr, Countdown und Stoppuhr als Textquelle (wie die Countdown-/Uhr-Skripte von OBS).

use super::media::{self, Cmd};
use super::text;
use crate::model::{ClockCfg, ClockMode};
use crate::shared::SourceSlot;
use chrono::{Local, NaiveTime, Timelike};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Restzeit bzw. Laufzeit in Sekunden formatieren.
pub fn format_span(secs: i64, format: &str) -> String {
    let s = secs.max(0);
    let (h, m, sec) = (s / 3600, (s / 60) % 60, s % 60);
    if format.trim().is_empty() {
        return if h > 0 { format!("{h}:{m:02}:{sec:02}") } else { format!("{m:02}:{sec:02}") };
    }
    format
        .replace("{hh}", &format!("{h:02}"))
        .replace("{mm}", &format!("{m:02}"))
        .replace("{ss}", &format!("{sec:02}"))
        .replace("{h}", &h.to_string())
        .replace("{m}", &(s / 60).to_string())
        .replace("{s}", &s.to_string())
}

/// Sekunden bis zur nächsten Uhrzeit „HH:MM[:SS]“ (heute oder, falls vorbei, morgen nicht: dann 0).
pub fn secs_until(until: &str, now: chrono::NaiveTime) -> i64 {
    let t = NaiveTime::parse_from_str(until.trim(), "%H:%M:%S").or_else(|_| NaiveTime::parse_from_str(until.trim(), "%H:%M"));
    match t {
        Ok(t) => (t.num_seconds_from_midnight() as i64 - now.num_seconds_from_midnight() as i64).max(0),
        Err(_) => 0,
    }
}

/// Der anzuzeigende Text zu einem Zeitpunkt.
pub fn text_at(cfg: &ClockCfg, now: chrono::DateTime<Local>, elapsed: i64) -> String {
    let body = match cfg.mode {
        ClockMode::Time => {
            let f = if cfg.format.trim().is_empty() { "%H:%M:%S" } else { cfg.format.as_str() };
            // Ungültige Formate nicht abstürzen lassen.
            let items: Vec<_> = chrono::format::StrftimeItems::new(f).collect();
            if items.iter().any(|i| matches!(i, chrono::format::Item::Error)) {
                now.format("%H:%M:%S").to_string()
            } else {
                now.format_with_items(items.into_iter()).to_string()
            }
        }
        ClockMode::CountdownTo => {
            let left = secs_until(&cfg.until, now.time());
            if left == 0 && !cfg.end_text.is_empty() {
                return cfg.end_text.clone();
            }
            format_span(left, &cfg.format)
        }
        ClockMode::CountdownFor => {
            let left = cfg.duration_s as i64 - elapsed;
            if left <= 0 && !cfg.end_text.is_empty() {
                return cfg.end_text.clone();
            }
            format_span(left, &cfg.format)
        }
        ClockMode::Stopwatch => format_span(elapsed, &cfg.format),
    };
    format!("{}{}{}", cfg.prefix, body, cfg.suffix)
}

pub fn start(cfg: ClockCfg, slot: Arc<SourceSlot>) -> Box<dyn FnOnce() + Send> {
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    std::thread::Builder::new()
        .name("clock".into())
        .spawn(move || {
            let ctl = media::ctl(cfg.uid);
            ctl.cmds_clear();
            let mut started: Option<Instant> = None;
            let mut paused_at: Option<Instant> = None;
            let mut last = String::new();
            while !s2.load(Ordering::Relaxed) {
                if started.is_none() && media::is_shown(cfg.uid) {
                    started = Some(Instant::now());
                }
                while let Some(cmd) = ctl.pop_cmd() {
                    match cmd {
                        Cmd::Restart | Cmd::Stop => {
                            started = Some(Instant::now());
                            paused_at = if cmd == Cmd::Stop { Some(Instant::now()) } else { None };
                        }
                        Cmd::Pause => paused_at = paused_at.or(Some(Instant::now())),
                        Cmd::Play | Cmd::Toggle => {
                            if let Some(p) = paused_at.take() {
                                if let Some(s) = started.as_mut() {
                                    *s += p.elapsed();
                                }
                            } else if cmd == Cmd::Toggle {
                                paused_at = Some(Instant::now());
                            }
                        }
                        _ => {}
                    }
                    ctl.state.lock().playing = paused_at.is_none();
                }
                let elapsed = match (started, paused_at) {
                    (Some(s), Some(p)) => p.duration_since(s).as_secs() as i64,
                    (Some(s), None) => s.elapsed().as_secs() as i64,
                    _ => 0,
                };
                let t = text_at(&cfg, Local::now(), elapsed);
                if t != last {
                    match text::render_ext(&t, cfg.size, cfg.color, cfg.shadow, &cfg.ext) {
                        Some((w, h, d)) => slot.put(w, h, d, true),
                        None => slot.set_status("Keine Schriftart gefunden"),
                    }
                    last = t;
                }
                // Kurz nach dem Sekundenwechsel aufwachen.
                let ms = 1000 - (Local::now().nanosecond() / 1_000_000).min(999);
                std::thread::sleep(Duration::from_millis((ms as u64 + 5).min(250)));
            }
        })
        .ok();
    Box::new(move || stop.store(true, Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_and_countdowns() {
        assert_eq!(format_span(65, ""), "01:05");
        assert_eq!(format_span(3725, ""), "1:02:05");
        assert_eq!(format_span(3725, "{hh}:{mm}:{ss}"), "01:02:05");
        assert_eq!(format_span(-5, ""), "00:00");
        let now = NaiveTime::from_hms_opt(17, 58, 30).unwrap();
        assert_eq!(secs_until("18:00", now), 90);
        assert_eq!(secs_until("17:00", now), 0);
        assert_eq!(secs_until("kaputt", now), 0);
        let cfg = ClockCfg { mode: ClockMode::CountdownFor, duration_s: 10, prefix: "Noch ".into(), ..Default::default() };
        assert_eq!(text_at(&cfg, Local::now(), 3), "Noch 00:07");
        assert_eq!(text_at(&cfg, Local::now(), 12), cfg.end_text);
        let bad = ClockCfg { format: "%Q%".into(), ..Default::default() };
        assert!(!text_at(&bad, Local::now(), 0).is_empty());
    }
}
