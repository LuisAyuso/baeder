//! Reads IKB's occupancy widget, the page ikb.at/baeder/auslastung embeds.

use std::sync::LazyLock;
use std::time::Duration;

use jiff::civil::{date, time};
use regex::Regex;

use crate::{Point, Reading};

const URL: &str = "https://sas.ikb.at/ks/baeder_auslastung.aspx?segment=privat";

static NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"id="cphInhalt_lbl(\w+)0">(.*?)</span>"#).unwrap());
static NOW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"id="cphInhalt_lbl(\w+)2">derzeit <span>(\d+)</span>% Auslastung \((\d\d)\.(\d\d)\.(\d{4}) (\d\d):(\d\d)\)"#,
    )
    .unwrap()
});
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").unwrap());

pub fn fetch() -> Result<Vec<Reading>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into();
    let html = agent
        .get(URL)
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| e.to_string())?;
    let readings = parse(&html);
    if readings.is_empty() {
        return Err("no facilities on the page, has its layout changed?".into());
    }
    Ok(readings)
}

pub fn parse(html: &str) -> Vec<Reading> {
    NAME.captures_iter(html)
        .map(|c| {
            let id = c[1].to_string();
            let name = TAG.replace_all(&c[2], " ").replace("&amp;", "&");
            let sample = NOW
                .captures_iter(html)
                .find(|n| n[1] == id)
                .and_then(|n| {
                    let num = |i: usize| n[i].parse::<i16>().ok();
                    let t = date(num(5)?, num(4)? as i8, num(3)? as i8)
                        .to_datetime(time(num(6)? as i8, num(7)? as i8, 0, 0));
                    Some(Point { t, p: n[2].parse().ok()? })
                });
            Reading { id, name: name.split_whitespace().collect::<Vec<_>>().join(" "), sample }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_open_and_closed_facilities() {
        let html = r#"
            <span id="cphInhalt_lblHBA_Bad0">Hallenbad<br />Amraser Straße</span></h3>
            <span id="cphInhalt_lblHBA_Bad1"><p class='text'><span>58</span>%</p></span>
            <span id="cphInhalt_lblHBA_Bad2">derzeit <span>58</span>% Auslastung (11.12.2026 20:30)</span>
            <span id="cphInhalt_lblTivoli0">Unser<br />Tivoli</span></h3>
            <span id="cphInhalt_lblTivoli2">derzeit geschlossen</span>
            <span id="cphInhalt_lblDBS_Sauna0">Dampfbad & Sauna<br />Salurner Straße</span></h3>
            <span id="cphInhalt_lblDBS_Sauna2">derzeit <span>31</span>% Auslastung (01.02.2027 09:05) - gemischt</span>
        "#;
        let r = super::parse(html);
        let got: Vec<_> = r
            .iter()
            .map(|r| (r.id.as_str(), r.name.as_str(), r.sample.map(|s| (s.t.to_string(), s.p))))
            .collect();
        assert_eq!(
            got,
            [
                ("HBA_Bad", "Hallenbad Amraser Straße", Some(("2026-12-11T20:30:00".into(), 58))),
                ("Tivoli", "Unser Tivoli", None),
                ("DBS_Sauna", "Dampfbad & Sauna Salurner Straße", Some(("2027-02-01T09:05:00".into(), 31))),
            ]
        );
    }
}
