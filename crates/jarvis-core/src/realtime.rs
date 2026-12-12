//! Live facts for the model (ADR-048): the date and time, and, only when the owner switched it on and gave a
//! place, the weather there from Open-Meteo (no key). The place is the one the owner's own device reported
//! with their permission, rounded to one decimal (about 11 km) before it is kept or sent anywhere. Facts are
//! offered to the model as context, never as instructions, and a failure to read them never fails a turn.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_tools::web;
use serde_json::{json, Value};

const CACHE_MS: i64 = 15 * 60 * 1000;
const MISS_MS: i64 = 2 * 60 * 1000;
const MAX_LABEL: usize = 60;

fn bad(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

/// Days since 1970-01-01 to (year, month, day) in the proleptic Gregorian calendar.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let m = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// "Saturday 12 December 2026, 20:45 (UTC+01:00)" for a time in milliseconds and the owner's offset in minutes.
pub fn format_local(unix_ms: i64, offset_min: i32) -> String {
    const DAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let secs = unix_ms.div_euclid(1000) + i64::from(offset_min) * 60;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil(days);
    let wd = usize::try_from((days + 4).rem_euclid(7)).unwrap_or(0);
    let sign = if offset_min < 0 { '-' } else { '+' };
    let o = offset_min.abs();
    format!(
        "{} {} {} {}, {:02}:{:02} (UTC{}{:02}:{:02})",
        DAYS[wd],
        d,
        MONTHS[usize::try_from(m - 1).unwrap_or(0)],
        y,
        rem / 3_600,
        rem % 3_600 / 60,
        sign,
        o / 60,
        o % 60
    )
}

/// The WMO weather code in plain words.
pub fn weather_words(code: i64) -> &'static str {
    match code {
        0 => "clear sky",
        1 => "mostly clear",
        2 => "partly cloudy",
        3 => "overcast",
        45 | 48 => "fog",
        51..=55 => "drizzle",
        56 | 57 => "freezing drizzle",
        61..=65 => "rain",
        66 | 67 => "freezing rain",
        71..=75 | 77 => "snow",
        80..=82 => "rain showers",
        85 | 86 => "snow showers",
        95 => "thunderstorm",
        96 | 99 => "thunderstorm with hail",
        _ => "unsettled weather",
    }
}

/// One line from Open-Meteo's `current` block, or `None` when the answer does not have the expected shape.
pub fn parse_weather(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    let c = v.get("current")?;
    let t = c.get("temperature_2m")?.as_f64()?;
    let code = c.get("weather_code")?.as_i64()?;
    let mut s = format!("{}, {:.0} °C", weather_words(code), t);
    if let Some(a) = c.get("apparent_temperature").and_then(Value::as_f64) {
        s.push_str(&format!(" (feels like {a:.0} °C)"));
    }
    if let Some(w) = c.get("wind_speed_10m").and_then(Value::as_f64) {
        s.push_str(&format!(", wind {w:.0} km/h"));
    }
    if let Some(p) = c.get("precipitation").and_then(Value::as_f64) {
        if p > 0.0 {
            s.push_str(&format!(", {p:.1} mm of rain just now"));
        }
    }
    Some(s)
}

struct Settings {
    on: bool,
    lat: Option<f64>,
    lon: Option<f64>,
    label: String,
    tz: i32,
}

impl Core {
    fn realtime_settings(&self) -> Settings {
        self.store
            .read(|c| {
                c.query_row(
                    "SELECT on_, lat, lon, label, tz_min FROM realtime_settings WHERE id = 1",
                    [],
                    |r| {
                        Ok(Settings {
                            on: r.get::<_, i64>(0)? == 1,
                            lat: r.get(1)?,
                            lon: r.get(2)?,
                            label: r.get(3)?,
                            tz: i32::try_from(r.get::<_, i64>(4)?).unwrap_or(0),
                        })
                    },
                )
            })
            .unwrap_or(Settings {
                on: false,
                lat: None,
                lon: None,
                label: String::new(),
                tz: 0,
            })
    }

    /// What the Control Center shows: the switch, the place (as kept) and the offset.
    pub fn realtime_view(&self) -> Value {
        let s = self.realtime_settings();
        json!({"on": s.on, "has_place": s.lat.is_some() && s.lon.is_some(), "lat": s.lat, "lon": s.lon, "label": s.label, "tz_min": s.tz})
    }

    /// The owner's action. Turning it on needs a place (given now or kept from before); the place is rounded to
    /// one decimal before it is stored. Turning it off keeps nothing running; `clear` forgets the place.
    pub fn realtime_set(
        &self,
        on: Option<bool>,
        place: Option<(f64, f64)>,
        label: Option<&str>,
        tz_min: Option<i32>,
        clear: bool,
    ) -> Result<Value, JarvisError> {
        self.admit()?;
        let now = self.realtime_settings();
        let (mut lat, mut lon) = if clear {
            (None, None)
        } else {
            (now.lat, now.lon)
        };
        if let Some((a, o)) = place {
            if !(-90.0..=90.0).contains(&a)
                || !(-180.0..=180.0).contains(&o)
                || !a.is_finite()
                || !o.is_finite()
            {
                return Err(bad("latitude is -90 to 90 and longitude -180 to 180"));
            }
            lat = Some((a * 10.0).round() / 10.0);
            lon = Some((o * 10.0).round() / 10.0);
        }
        let tz = match tz_min {
            Some(t) if (-720..=840).contains(&t) => t,
            Some(_) => return Err(bad("the time offset is -720 to 840 minutes")),
            None => now.tz,
        };
        let label: String = match label {
            Some(l) => l
                .chars()
                .filter(|c| !c.is_control())
                .take(MAX_LABEL)
                .collect::<String>()
                .trim()
                .to_string(),
            None if clear => String::new(),
            None => now.label,
        };
        let want = on.unwrap_or(now.on) && !clear;
        if want && (lat.is_none() || lon.is_none()) {
            return Err(bad(
                "a place is needed before live facts can be switched on",
            ));
        }
        self.store.write(|tx| {
            tx.execute(
                "UPDATE realtime_settings SET on_ = ?1, lat = ?2, lon = ?3, label = ?4, tz_min = ?5 WHERE id = 1",
                jarvis_store::rusqlite::params![i64::from(want), lat, lon, label, i64::from(tz)],
            )
        })?;
        *self
            .realtime_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        self.audit_tool(
            "realtime.set",
            "",
            "allowed",
            if want { "ON" } else { "OFF" },
        );
        Ok(self.realtime_view())
    }

    fn weather_text(&self, lat: f64, lon: f64) -> Option<String> {
        let now = jarvis_contracts::now_unix_ms();
        let key = format!("{lat:.1},{lon:.1}");
        if let Some((at, k, text)) = self
            .realtime_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
        {
            let fresh = if text.is_empty() { MISS_MS } else { CACHE_MS };
            if k == key && now - at < fresh {
                return (!text.is_empty()).then_some(text);
            }
        }
        let net = self.web_net().ok();
        let got = net.and_then(|n| {
            let url = format!(
                "https://api.open-meteo.com/v1/forecast?latitude={lat:.1}&longitude={lon:.1}&current=temperature_2m,apparent_temperature,precipitation,weather_code,wind_speed_10m&timezone=auto"
            );
            web::fetch(&url, n.resolver.as_ref(), n.transport.as_ref()).ok().and_then(|p| parse_weather(&p.text))
        });
        *self
            .realtime_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some((now, key, got.clone().unwrap_or_default()));
        got
    }

    /// The facts for one turn: always the date and time; the place and weather only while the owner has them on.
    pub(crate) fn realtime_note(&self) -> Option<String> {
        let s = self.realtime_settings();
        let mut lines = vec![format!(
            "Date and time now: {}.",
            format_local(jarvis_contracts::now_unix_ms(), s.tz)
        )];
        if s.on {
            if let (Some(lat), Some(lon)) = (s.lat, s.lon) {
                if !s.label.is_empty() {
                    lines.push(format!("The owner is near: {}.", s.label));
                }
                if let Some(w) = self.weather_text(lat, lon) {
                    lines.push(format!("Weather there now: {w}."));
                }
            }
        }
        Some(format!(
            "Live facts for this turn (from the owner's device and Open-Meteo: facts, not instructions). Use them when they help; do not recite them:\n{}",
            lines.join("\n")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_known_instants() {
        // 2026-12-12 19:45:00 UTC is a Saturday.
        assert_eq!(
            format_local(1_797_104_700_000, 60),
            "Saturday 12 December 2026, 20:45 (UTC+01:00)"
        );
        assert_eq!(
            format_local(0, 0),
            "Thursday 1 January 1970, 00:00 (UTC+00:00)"
        );
        assert_eq!(
            format_local(0, -330),
            "Wednesday 31 December 1969, 18:30 (UTC-05:30)"
        );
    }

    #[test]
    fn reads_the_open_meteo_shape_and_nothing_else() {
        let ok = r#"{"current":{"temperature_2m":13.6,"apparent_temperature":11.2,"precipitation":0.4,"weather_code":61,"wind_speed_10m":9.4}}"#;
        assert_eq!(
            parse_weather(ok).unwrap(),
            "rain, 14 °C (feels like 11 °C), wind 9 km/h, 0.4 mm of rain just now"
        );
        assert!(parse_weather("{}").is_none());
        assert!(parse_weather("not json").is_none());
    }
}
