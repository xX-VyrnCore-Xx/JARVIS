//! Live facts for the model (ADR-048): the time always, the weather only when the owner switched it on and
//! gave a place; the place is rounded; the weather is read at most once in fifteen minutes; a network failure
//! never fails a turn. A fake network stands in for Open-Meteo.
use jarvis_contracts::JarvisError;
use jarvis_core::converse::Responder;
use jarvis_core::policy::Gate;
use jarvis_core::web::WebNet;
use jarvis_core::{Core, CoreConfig};
use jarvis_tools::web::{Resolver, Response, Transport, Url};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jrt-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn start(tag: &str) -> Arc<Core> {
    let mut c = CoreConfig::new(&tmp(tag), Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    Core::start(c, Gate::default()).unwrap()
}

struct Names;
impl Resolver for Names {
    fn resolve(&self, _: &str) -> Result<Vec<IpAddr>, String> {
        Ok(vec!["93.184.216.34".parse().unwrap()])
    }
}
struct Net {
    asked: Mutex<Vec<String>>,
    fail: bool,
}
impl Transport for Net {
    fn get(&self, url: &Url, _: IpAddr, _: usize) -> Result<Response, String> {
        self.asked.lock().unwrap().push(url.as_string());
        if self.fail {
            return Err("down".into());
        }
        Ok(Response {
            status: 200,
            content_type: Some("application/json".into()),
            body: br#"{"current":{"temperature_2m":21.2,"weather_code":2,"wind_speed_10m":7.0}}"#
                .to_vec(),
            location: None,
        })
    }
}

struct Spy(Mutex<Vec<(String, String)>>);
impl Responder for Spy {
    fn respond(&self, _: &str) -> Result<String, JarvisError> {
        Ok("ok".into())
    }
    fn respond_in(&self, h: &[(String, String)], _: &str) -> Result<String, JarvisError> {
        *self.0.lock().unwrap() = h.to_vec();
        Ok("ok".into())
    }
}

fn setup(tag: &str, fail: bool) -> (Arc<Core>, Arc<Net>, Arc<Spy>) {
    let core = start(tag);
    let net = Arc::new(Net {
        asked: Mutex::new(vec![]),
        fail,
    });
    core.attach_web(Arc::new(WebNet {
        resolver: Arc::new(Names),
        transport: net.clone(),
    }));
    let spy = Arc::new(Spy(Mutex::new(vec![])));
    core.set_responder(spy.clone());
    (core, net, spy)
}

fn context(spy: &Spy) -> String {
    spy.0
        .lock()
        .unwrap()
        .iter()
        .filter(|(r, _)| r == "context")
        .map(|(_, t)| t.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn off_by_default_the_model_gets_the_time_and_nothing_about_a_place() {
    let (core, net, spy) = setup("off", false);
    let p = core.create_project("T").unwrap();
    core.converse(&p, None, "What day is it?", false).unwrap();
    let c = context(&spy);
    assert!(
        c.contains("Date and time now:") && !c.contains("Weather") && !c.contains("near"),
        "{c}"
    );
    assert!(
        net.asked.lock().unwrap().is_empty(),
        "nothing is read from the network while it is off"
    );
    assert!(
        core.realtime_set(Some(true), None, None, None, false)
            .is_err(),
        "no place, no switch"
    );
    core.shutdown();
}

#[test]
fn on_with_a_place_adds_the_weather_once_per_quarter_hour_and_rounds_the_place() {
    let (core, net, spy) = setup("on", false);
    let v = core
        .realtime_set(
            Some(true),
            Some((45.4642, 9.1900)),
            Some("Milan"),
            Some(60),
            false,
        )
        .unwrap();
    assert_eq!(
        (v["lat"].as_f64(), v["lon"].as_f64()),
        (Some(45.5), Some(9.2)),
        "kept to one decimal"
    );
    let p = core.create_project("T").unwrap();
    core.converse(&p, None, "Do I need a coat?", false).unwrap();
    core.converse(&p, None, "And tomorrow?", false).unwrap();
    let c = context(&spy);
    assert!(
        c.contains("near: Milan") && c.contains("partly cloudy, 21 °C"),
        "{c}"
    );
    let asked = net.asked.lock().unwrap().clone();
    assert_eq!(
        asked.len(),
        1,
        "read once, then served from the cache: {asked:?}"
    );
    assert!(
        asked[0].starts_with("https://api.open-meteo.com/")
            && asked[0].contains("latitude=45.5&longitude=9.2"),
        "{}",
        asked[0]
    );
    assert!(
        !asked[0].contains("45.46"),
        "the exact place never leaves the core"
    );
    let off = core
        .realtime_set(Some(false), None, None, None, false)
        .unwrap();
    assert_eq!(off["on"], false);
    core.shutdown();
}

#[test]
fn a_broken_network_does_not_fail_the_turn_and_clearing_forgets_the_place() {
    let (core, _net, spy) = setup("fail", true);
    core.realtime_set(
        Some(true),
        Some((10.0, 20.0)),
        Some("Somewhere"),
        None,
        false,
    )
    .unwrap();
    let p = core.create_project("T").unwrap();
    core.converse(&p, None, "Hello", false).unwrap();
    let c = context(&spy);
    assert!(
        c.contains("near: Somewhere") && !c.contains("Weather"),
        "{c}"
    );
    let v = core.realtime_set(None, None, None, None, true).unwrap();
    assert_eq!(
        (
            v["on"].as_bool(),
            v["has_place"].as_bool(),
            v["label"].as_str()
        ),
        (Some(false), Some(false), Some(""))
    );
    assert!(
        core.realtime_set(Some(true), Some((95.0, 0.0)), None, None, false)
            .is_err(),
        "latitude out of range"
    );
    core.shutdown();
}
