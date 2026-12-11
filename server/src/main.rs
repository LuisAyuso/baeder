//! Collects IKB's pool and sauna occupancy every 15 minutes and serves its history.
//! `--mock` serves generated data instead, for testing the app.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

mod mock;
mod scrape;

const EVERY: Duration = Duration::from_secs(15 * 60);
const MAX_DAYS: i64 = 366;

static VIENNA: LazyLock<TimeZone> =
    LazyLock::new(|| TimeZone::get("Europe/Vienna").expect("bundled tzdb has Europe/Vienna"));

/// Wall-clock time in Innsbruck, which is what IKB's timestamps are in.
fn vienna_now() -> DateTime {
    jiff::Zoned::now().with_time_zone(VIENNA.clone()).datetime()
}

/// A facility as one scrape saw it; `sample` is `None` while it's closed.
pub struct Reading {
    pub id: String,
    pub name: String,
    pub sample: Option<Point>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
pub struct Point {
    /// Innsbruck wall-clock time.
    pub t: DateTime,
    /// Percent of capacity.
    pub p: u8,
}

#[derive(Serialize, Clone)]
struct Facility {
    id: String,
    name: String,
    /// `None` while closed.
    now: Option<Point>,
}

#[derive(Default)]
struct Store {
    facilities: BTreeMap<String, Facility>,
    /// Per facility, in time order.
    history: BTreeMap<String, Vec<Point>>,
    log: Option<File>,
}

impl Store {
    /// Loads the history in `path` (lines of `id;time;percent`) and appends new samples to it.
    fn open(path: &str) -> std::io::Result<Store> {
        let mut s = Store::default();
        if let Ok(f) = File::open(path) {
            for line in BufReader::new(f).lines() {
                let line = line?;
                let mut it = line.split(';');
                let (Some(id), Some(Ok(t)), Some(Ok(p))) =
                    (it.next(), it.next().map(str::parse), it.next().map(str::parse))
                else {
                    eprintln!("skipping bad line in {path}: {line}");
                    continue;
                };
                s.push(id, Point { t, p });
            }
        }
        s.log = Some(OpenOptions::new().create(true).append(true).open(path)?);
        Ok(s)
    }

    /// Adds `pt` unless the facility already has it, as IKB repeats the last
    /// reading until it takes a new one.
    fn push(&mut self, id: &str, pt: Point) -> bool {
        let h = self.history.entry(id.to_string()).or_default();
        if h.last().is_some_and(|l| l.t >= pt.t) {
            return false;
        }
        h.push(pt);
        true
    }

    fn record(&mut self, readings: Vec<Reading>) {
        for r in readings {
            if let Some(pt) = r.sample
                && self.push(&r.id, pt)
                && let Some(log) = &mut self.log
                && let Err(e) = writeln!(log, "{};{};{}", r.id, pt.t, pt.p)
            {
                eprintln!("can't write history: {e}");
            }
            let f = Facility { id: r.id, name: r.name, now: r.sample };
            self.facilities.insert(f.id.clone(), f);
        }
    }

    fn since(&self, id: &str, from: DateTime) -> Option<Vec<Point>> {
        if !self.facilities.contains_key(id) && !self.history.contains_key(id) {
            return None;
        }
        let h = self.history.get(id).map_or(&[][..], Vec::as_slice);
        Some(h[h.partition_point(|p| p.t < from)..].to_vec())
    }
}

type Shared = Arc<Mutex<Store>>;

async fn facilities(State(s): State<Shared>) -> Json<Vec<Facility>> {
    Json(s.lock().unwrap().facilities.values().cloned().collect())
}

#[derive(Deserialize)]
struct Range {
    days: Option<i64>,
}

async fn history(
    State(s): State<Shared>,
    Path(id): Path<String>,
    Query(q): Query<Range>,
) -> Result<Json<Vec<Point>>, StatusCode> {
    let days = q.days.unwrap_or(7).clamp(1, MAX_DAYS);
    let from = vienna_now() - jiff::SignedDuration::from_hours(24 * days);
    let points = s.lock().unwrap().since(&id, from);
    points.map(Json).ok_or(StatusCode::NOT_FOUND)
}

async fn collect(store: Shared, source: fn() -> Result<Vec<Reading>, String>) {
    let mut tick = tokio::time::interval(EVERY);
    loop {
        tick.tick().await;
        match tokio::task::spawn_blocking(source).await {
            Ok(Ok(readings)) => store.lock().unwrap().record(readings),
            Ok(Err(e)) => eprintln!("collect failed: {e}"),
            Err(e) => eprintln!("collect panicked: {e}"),
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mock = std::env::args().any(|a| a == "--mock");
    let addr = std::env::var("BAEDER_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".into());
    let (store, source): (Store, fn() -> _) = if mock {
        let mut s = Store::default();
        for slot in mock::history(vienna_now(), 30) {
            s.record(slot);
        }
        (s, mock::now)
    } else {
        let path = std::env::var("BAEDER_DATA").unwrap_or_else(|_| "baeder.csv".into());
        (Store::open(&path)?, scrape::fetch)
    };
    let store = Arc::new(Mutex::new(store));
    tokio::spawn(collect(store.clone(), source));

    let app = Router::new()
        .route("/api/facilities", get(facilities))
        .route("/api/history/{id}", get(history))
        .with_state(store);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    println!("listening on {addr}{}", if mock { " with mock data" } else { "" });
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(t: &str, p: Option<u8>) -> Vec<Reading> {
        vec![Reading {
            id: "HBA_Bad".into(),
            name: "Hallenbad Amraser Straße".into(),
            sample: p.map(|p| Point { t: t.parse().unwrap(), p }),
        }]
    }

    #[test]
    fn keeps_each_reading_once_and_serves_a_range() {
        let mut s = Store::default();
        s.record(reading("2026-12-11T10:00", Some(20)));
        s.record(reading("2026-12-11T10:00", Some(20)));
        s.record(reading("2026-12-11T10:15", Some(30)));
        s.record(reading("2026-12-11T10:15", None));
        let all = s.since("HBA_Bad", "2026-12-01T00:00".parse().unwrap()).unwrap();
        assert_eq!(all.iter().map(|p| p.p).collect::<Vec<_>>(), [20, 30]);
        let late = s.since("HBA_Bad", "2026-12-11T10:10".parse().unwrap()).unwrap();
        assert_eq!(late.len(), 1);
        assert!(s.facilities["HBA_Bad"].now.is_none());
        assert!(s.since("nope", DateTime::MIN).is_none());
    }
}
