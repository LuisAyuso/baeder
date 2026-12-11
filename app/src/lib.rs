//! Occupancy of Innsbruck's IKB pools and saunas, from baeder-server.

use std::rc::Rc;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use dfui::source::Polled;
use dfui::taffy::AlignItems;
use dfui::widgets::{
    Snapshot, Styled, button, column, container, heading, icon, page, progress, row, scroll,
    segmented, spinner, stateful, stream_builder, text,
};
use dfui::{App, Color, Element, Handle, Latest, Role, Shape, blocking, polled};
use dfui_plot::{Stat, bar, boxplot, line, plot};
use jiff::civil::DateTime;
use serde::Deserialize;
use serde::de::DeserializeOwned;

/// Set `BAEDER_API` at build time for a phone; the default reaches the
/// development machine from the emulator or the desktop.
pub const API: &str = match option_env!("BAEDER_API") {
    Some(url) => url,
    None if cfg!(target_os = "android") => "http://10.0.2.2:8080",
    None => "http://127.0.0.1:8080",
};
const REFRESH: Duration = Duration::from_secs(5 * 60);
const RETRY: Duration = Duration::from_secs(10);
const RANGES: [(&str, f64); 3] = [("Heute", 1.0), ("7 Tage", 7.0), ("30 Tage", 30.0)];
const HISTORY_DAYS: u32 = 30;

#[derive(Deserialize, Clone)]
pub struct Facility {
    pub id: String,
    pub name: String,
    /// `None` while closed.
    pub now: Option<Point>,
}

impl Facility {
    fn sauna(&self) -> bool {
        self.id.ends_with("Sauna")
    }
}

#[derive(Deserialize, Clone, Copy)]
pub struct Point {
    /// Innsbruck wall-clock time.
    pub t: DateTime,
    pub p: u8,
}

fn vienna_now() -> DateTime {
    static VIENNA: LazyLock<jiff::tz::TimeZone> =
        LazyLock::new(|| jiff::tz::TimeZone::get("Europe/Vienna").expect("bundled tzdb"));
    jiff::Zoned::now().with_time_zone(VIENNA.clone()).datetime()
}

fn get<T: DeserializeOwned>(path: &str) -> Result<T, String> {
    static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .build()
            .into()
    });
    let body = AGENT
        .get(format!("{API}{path}"))
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| e.to_string())?;
    serde_json::from_str(&body).map_err(|e| e.to_string())
}

/// Calls `fetch` on a thread now and again every few minutes, sooner after a failure.
fn poll<T: Send + 'static>(
    fetch: impl Fn() -> Result<T, String> + Send + Sync + 'static,
) -> Polled<Result<T, String>> {
    let fetch = Arc::new(fetch);
    polled(
        move || {
            let fetch = fetch.clone();
            blocking(move |_| fetch())
        },
        |r| Some(if r.is_ok() { REFRESH } else { RETRY }),
    )
}

#[derive(Clone)]
struct Icons {
    pool: Shape,
    sauna: Shape,
    closed: Shape,
    offline: Shape,
}

pub struct Baeder {
    icons: Icons,
}

impl Baeder {
    pub fn new() -> Self {
        macro_rules! shape {
            ($name:literal) => {
                Shape::from_bytes(include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/assets/",
                    $name,
                    ".path"
                )))
                .expect(concat!("bundled icon ", $name))
            };
        }
        let icons = Icons {
            pool: shape!("waves-ladder"),
            sauna: shape!("flame"),
            closed: shape!("door-closed"),
            offline: shape!("cloud-off"),
        };
        Baeder { icons }
    }
}

impl Default for Baeder {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Default)]
struct Ui {
    open: Option<Facility>,
    range: usize,
}

impl App for Baeder {
    fn view(&self) -> Element {
        let icons = self.icons.clone();
        stateful(move |ui: &Ui, h| match &ui.open {
            None => list_page(&icons, h),
            Some(f) => detail_page(&icons, f, ui.range, h),
        })
        .into()
    }

    fn title(&self) -> String {
        "Bäder Innsbruck".into()
    }
}

type Loaded<T> = Snapshot<Latest<Result<T, String>>>;

fn list_page(icons: &Icons, h: Handle<Ui>) -> Element {
    let icons = icons.clone();
    let list = stream_builder(
        (),
        |_| poll(|| get::<Vec<Facility>>("/api/facilities")),
        move |snap: &Loaded<Vec<Facility>>| -> Element {
            match snap.data.get() {
                None => loading(),
                Some(Err(e)) => offline(&icons, e),
                Some(Ok(all)) => {
                    let section = |title: &str, sauna: bool| -> Vec<Element> {
                        let mut fs: Vec<&Facility> =
                            all.iter().filter(|f| f.sauna() == sauna).collect();
                        fs.sort_by_key(|f| (f.now.is_none(), f.name.clone()));
                        let rows = fs.into_iter().map(|f| facility_row(&icons, f, h));
                        std::iter::once(
                            text(title).size(14.0).color(Role::Muted).padding_top(12.0).into(),
                        )
                        .chain(rows)
                        .collect()
                    };
                    let mut items = section("Hallenbäder", false);
                    items.extend(section("Saunen", true));
                    scroll(column(items).gap(4.0)).fill().into()
                }
            }
        },
    );
    page(heading("Bäder Innsbruck")).child(list.fill()).into()
}

fn level(p: u8) -> Color {
    match p {
        0..50 => Color::hex(0x2e9d5b),
        50..80 => Color::hex(0xe0a03b),
        _ => Color::hex(0xd64545),
    }
}

fn when(t: DateTime) -> String {
    let fmt = if t.date() == vienna_now().date() { "%H:%M" } else { "%d.%m. %H:%M" };
    t.strftime(fmt).to_string()
}

fn facility_row(icons: &Icons, f: &Facility, h: Handle<Ui>) -> Element {
    let (shape, status): (&Shape, Element) = match f.now {
        Some(pt) => (
            if f.sauna() { &icons.sauna } else { &icons.pool },
            column([
                progress(f32::from(pt.p) / 100.0).accent(level(pt.p)).into(),
                text(format!("{} % · {}", pt.p, when(pt.t)))
                    .size(13.0)
                    .color(Role::Muted)
                    .into(),
            ])
            .gap(6.0)
            .into(),
        ),
        None => (
            &icons.closed,
            text("geschlossen").size(13.0).color(Role::Muted).into(),
        ),
    };
    let open = f.clone();
    button(
        row([
            icon(shape).size(28.0).into(),
            column([text(f.name.clone()).into(), status])
                .gap(6.0)
                .grow(1.0)
                .into(),
        ])
        .gap(16.0)
        .padding_xy(4.0, 10.0)
        .align(AlignItems::CENTER),
    )
    .list_item()
    .on_click(move |cx| {
        let f = open.clone();
        cx.update(h, move |ui: &mut Ui| ui.open = Some(f));
    })
    .into()
}

fn detail_page(icons: &Icons, f: &Facility, range: usize, h: Handle<Ui>) -> Element {
    let icons = icons.clone();
    let id = f.id.clone();
    let charts = stream_builder(
        id.clone(),
        move |_| {
            let path = format!("/api/history/{id}?days={HISTORY_DAYS}");
            poll(move || get::<Vec<Point>>(&path))
        },
        move |snap: &Loaded<Vec<Point>>| -> Element {
            match snap.data.get() {
                None => loading(),
                Some(Err(e)) => offline(&icons, e),
                Some(Ok(points)) => charts(points, range),
            }
        },
    );
    page(heading(f.name.clone()))
        .back(move |cx| cx.update(h, |ui: &mut Ui| ui.open = None))
        .child(
            segmented(RANGES.map(|r| r.0), range)
                .on_change(move |cx, i| cx.update(h, move |ui: &mut Ui| ui.range = i)),
        )
        .child(charts.fill())
        .into()
}

/// A sample placed for plotting.
struct Row {
    /// Days from now, negative.
    ago: f64,
    /// Hour of the day, with minutes as a fraction.
    hour: f64,
    /// Calendar day relative to today, so 0 is today.
    day: i32,
    p: f64,
}

fn rows(points: &[Point], now: DateTime) -> Rc<[Row]> {
    points
        .iter()
        .map(|pt| Row {
            ago: pt.t.duration_since(now).as_secs_f64() / 86_400.0,
            hour: f64::from(pt.t.hour()) + f64::from(pt.t.minute()) / 60.0,
            day: (pt.t.date() - now.date()).get_days(),
            p: f64::from(pt.p),
        })
        .collect()
}

fn charts(points: &[Point], range: usize) -> Element {
    if points.is_empty() {
        return message("Keine Daten in den letzten 30 Tagen.");
    }
    let data = rows(points, vienna_now());
    let days = RANGES[range].1;
    let hourly = |r: &Row| r.hour.floor() + 0.5;
    let history = if range == 0 {
        plot(&data)
            .layer(
                line()
                    .x(hourly)
                    .y(|r: &Row| r.p)
                    .stat(Stat::Mean)
                    .smooth()
                    .color(Role::Muted)
                    .name("Ø 30 Tage"),
            )
            .layer(
                line()
                    .x(|r: &Row| r.hour)
                    .y(|r| r.p)
                    .filter(|r| r.day == 0)
                    .color(Role::Accent)
                    .name("Heute"),
            )
            .x_range(6.0..22.0)
            .x_label("Uhr")
    } else if range == 1 {
        plot(&data)
            .layer(
                line()
                    .x(|r: &Row| r.ago)
                    .y(|r| r.p)
                    .filter(move |r| r.ago >= -days)
                    // A line per day, so nights stay empty instead of bridged.
                    .group(|r| r.day as u64)
                    .color(Role::Accent),
            )
            .x_range(-days..0.0)
            .x_label("Tage")
    } else {
        // A month of 15-minute samples is too dense for a line: a bar per day.
        let daily = |stat, color, name| {
            bar()
                .x(|r: &Row| f64::from(r.day))
                .y(|r| r.p)
                .stat(stat)
                .color(color)
                .name(name)
        };
        plot(&data)
            .layer(daily(Stat::Max, Role::Track, "Spitze"))
            .layer(daily(Stat::Mean, Role::Accent, "Ø"))
            .x_label("Tage")
    };
    let typical_days = if range == 0 { f64::from(HISTORY_DAYS) } else { days };
    let typical = plot(&data)
        .layer(
            boxplot()
                .x(|r: &Row| r.hour.floor())
                .y(|r| r.p)
                .filter(move |r| r.ago >= -typical_days),
        )
        .x_label("Uhr");
    let section = |title: String, e: Element| -> Element {
        column([
            text(title).size(14.0).color(Role::Muted).into(),
            column([e]).fill().into(),
        ])
        .gap(4.0)
        .fill()
        .into()
    };
    let span = if range == 0 { "30 Tage".to_string() } else { RANGES[range].0.to_string() };
    column([
        section("Verlauf".into(), history.y_range(0.0..100.0).y_label("%").into()),
        section(format!("Typischer Tag ({span})"), typical.y_range(0.0..100.0).y_label("%").into()),
    ])
    .gap(16.0)
    .padding_top(12.0)
    .fill()
    .into()
}

fn loading() -> Element {
    container(spinner().size(32.0)).padding(24.0).into()
}

fn message(s: &str) -> Element {
    container(text(s).color(Role::Muted)).padding(24.0).into()
}

fn offline(icons: &Icons, e: &str) -> Element {
    column([
        icon(&icons.offline).size(48.0).color(Role::Muted).into(),
        text("Server nicht erreichbar, neuer Versuch…").into(),
        text(format!("{API}: {e}")).size(12.0).color(Role::Muted).into(),
    ])
    .gap(8.0)
    .padding(24.0)
    .align(AlignItems::CENTER)
    .into()
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: dfui::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default().with_max_level(log::LevelFilter::Info),
    );
    dfui::run_android(Baeder::new(), app);
}
