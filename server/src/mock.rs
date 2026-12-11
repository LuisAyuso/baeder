//! Made-up readings for testing the app: daily rush hours, busier weekends, and
//! the awkward cases: facilities that are always closed, a two-day outage and a full sauna.

use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};

use jiff::civil::{DateTime, Weekday};
use jiff::{SignedDuration, Unit};

use crate::{Point, Reading};

const FACILITIES: [(&str, &str); 9] = [
    ("HBA_Bad", "Hallenbad Amraser Straße"),
    ("HBO_Bad", "Hallenbad Olympisches Dorf"),
    ("HBH_Bad", "Hallenbad Höttinger Au"),
    ("Tivoli", "Unser Tivoli"),
    ("Baggersee", "Badesee Rossau Baggersee"),
    ("HBA_Sauna", "Sauna Amraser Straße"),
    ("HBO_Sauna", "Sauna Olympisches Dorf"),
    ("HBH_Sauna", "Sauna Höttinger Au"),
    ("DBS_Sauna", "Dampfbad & Sauna Salurner Straße"),
];
const SLOT: SignedDuration = SignedDuration::from_mins(15);

pub fn now() -> Result<Vec<Reading>, String> {
    let now = crate::vienna_now();
    Ok(readings(now, slot(now)))
}

/// Every slot of the `days` before `now`, oldest first.
pub fn history(now: DateTime, days: i64) -> Vec<Vec<Reading>> {
    let end = slot(now);
    let mut t = end - SignedDuration::from_hours(24 * days);
    let mut out = Vec::new();
    while t < end {
        out.push(readings(now, t));
        t += SLOT;
    }
    out
}

fn slot(t: DateTime) -> DateTime {
    t.round(jiff::civil::DateTimeRound::new().smallest(Unit::Minute).increment(15).mode(jiff::RoundMode::Trunc))
        .unwrap()
}

fn readings(now: DateTime, t: DateTime) -> Vec<Reading> {
    FACILITIES
        .iter()
        .map(|&(id, name)| Reading {
            id: id.into(),
            name: name.into(),
            sample: occupancy(now, id, t).map(|p| Point { t, p }),
        })
        .collect()
}

fn occupancy(now: DateTime, id: &str, t: DateTime) -> Option<u8> {
    let h = t.hour() as f64 + t.minute() as f64 / 60.0;
    let sauna = id.ends_with("Sauna");
    let (open, close) = if sauna { (10.0, 22.0) } else { (6.5, 22.0) };
    let days_ago = (now.date() - t.date()).get_days();
    let outage = id == "HBH_Sauna" && (3..=4).contains(&days_ago);
    if matches!(id, "Tivoli" | "Baggersee") || outage || !(open..close).contains(&h) {
        return None;
    }
    let weekend = matches!(t.weekday(), Weekday::Saturday | Weekday::Sunday);
    let bump = |at: f64, width: f64, height: f64| height * (-((h - at) / width).powi(2)).exp();
    let mut p = 12.0 + if weekend {
        bump(11.0, 2.5, 55.0) + bump(16.0, 2.5, 65.0)
    } else {
        bump(7.0, 0.8, 40.0) + bump(12.5, 1.0, 35.0) + bump(18.5, 1.8, 70.0)
    };
    if id.starts_with("HBO") {
        p *= 0.3;
    }
    if id == "DBS_Sauna" && t.weekday() == Weekday::Saturday {
        p *= 3.0;
    }
    let noise = BuildHasherDefault::<DefaultHasher>::default().hash_one((id, t)) % 17;
    Some((p + noise as f64 - 8.0).clamp(0.0, 100.0).round() as u8)
}

#[cfg(test)]
mod tests {
    #[test]
    fn covers_the_awkward_cases() {
        let now: jiff::civil::DateTime = "2026-12-11T20:40".parse().unwrap();
        let slots = super::history(now, 30);
        assert_eq!(slots.len(), 30 * 96);
        let samples = |id: &str| {
            slots.iter().flatten().filter(|r| r.id == id).filter_map(|r| r.sample).collect::<Vec<_>>()
        };
        assert!(samples("Tivoli").is_empty());
        assert!(samples("DBS_Sauna").iter().any(|s| s.p == 100));
        assert!(!samples("HBH_Sauna").iter().any(|s| s.t.day() == 7 || s.t.day() == 8));
        assert!(samples("HBA_Bad").iter().all(|s| s.t.hour() >= 6));
    }
}
