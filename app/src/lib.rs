//! Occupancy of Innsbruck's IKB pools and saunas, from baeder-server.

use std::rc::Rc;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use dfui::source::Polled;
use dfui::taffy::AlignItems;
use dfui::widgets::{
    Snapshot, Styled, button, column, container, heading, icon, icon_button, page, progress, row,
    scroll, segmented, spacer, spinner, stateful, stream_builder, text, text_input,
};
use dfui::{App, Color, Element, EventCx, Handle, Latest, Role, Shape, blocking, polled};
use dfui_plot::{Stat, bar, boxplot, line, plot};
use jiff::civil::DateTime;
use serde::Deserialize;
use serde::de::DeserializeOwned;

mod store;

/// The server until one is set in the settings; `BAEDER_API` at build time
/// changes it, and the default reaches the development machine from the
/// emulator or the desktop.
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

/// An answer from the server, or the saved one while it can't be reached.
pub struct Fetched<T> {
    pub data: T,
    /// Why the server didn't answer, when `data` is the saved copy.
    pub offline: Option<String>,
}

fn download(server: &str, path: &str) -> Result<String, String> {
    static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .build()
            .into()
    });
    AGENT
        .get(format!("{server}{path}"))
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .map_err(|e| e.to_string())
}

fn get<T: DeserializeOwned>(server: &str, path: &str) -> Result<Fetched<T>, String> {
    let parse = |body: &str| serde_json::from_str(body).map_err(|e| e.to_string());
    match download(server, path) {
        Ok(body) => {
            let data = parse(&body)?;
            store::save(path, &body);
            Ok(Fetched { data, offline: None })
        }
        Err(e) => {
            let body = store::cached(path).ok_or_else(|| e.clone())?;
            Ok(Fetched { data: parse(&body)?, offline: Some(e) })
        }
    }
}

/// Calls `fetch` on a thread now and again every few minutes, sooner while offline.
fn poll<T: Send + 'static>(
    fetch: impl Fn() -> Result<Fetched<T>, String> + Send + Sync + 'static,
) -> Polled<Result<Fetched<T>, String>> {
    let fetch = Arc::new(fetch);
    polled(
        move || {
            let fetch = fetch.clone();
            blocking(move |_| fetch())
        },
        |r| match r {
            Ok(f) if f.offline.is_none() => Some(REFRESH),
            _ => Some(RETRY),
        },
    )
}

#[derive(Clone)]
struct Icons {
    pool: Shape,
    sauna: Shape,
    closed: Shape,
    offline: Shape,
    settings: Shape,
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
            settings: shape!("settings"),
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
enum Screen {
    #[default]
    List,
    Detail(Facility),
    Settings,
}

#[derive(Default)]
struct Ui {
    screen: Screen,
    range: usize,
    /// The server address being edited in the settings.
    draft: String,
    /// Why the draft couldn't be saved.
    error: Option<String>,
}

impl App for Baeder {
    fn view(&self) -> Element {
        let icons = self.icons.clone();
        stateful(move |ui: &Ui, h| match &ui.screen {
            Screen::List => list_page(&icons, h),
            Screen::Detail(f) => detail_page(&icons, f, ui.range, h),
            Screen::Settings => settings_page(ui, h),
        })
        .into()
    }

    fn title(&self) -> String {
        "Bäder Innsbruck".into()
    }
}

type Loaded<T> = Snapshot<Latest<Result<Fetched<T>, String>>>;

fn open_settings(cx: &mut EventCx, h: Handle<Ui>) {
    cx.update(h, |ui: &mut Ui| {
        ui.draft = store::server();
        ui.error = None;
        ui.screen = Screen::Settings;
    });
}

/// `content` under a note that it's the saved copy, while offline.
fn with_banner(icons: &Icons, offline: &Option<String>, content: Element) -> Element {
    let Some(e) = offline else { return content };
    let banner = row([
        icon(&icons.offline).size(20.0).color(Role::Muted).into(),
        column([
            text("Server nicht erreichbar, gespeicherte Daten").size(13.0).into(),
            text(e.clone()).size(11.0).color(Role::Muted).max_lines(1).into(),
        ])
        .gap(2.0)
        .grow(1.0)
        .min_width(0.0)
        .into(),
    ])
    .gap(10.0)
    .align(AlignItems::CENTER);
    column([
        container(banner).bg(Role::Track).radius(8.0).padding(10.0).into(),
        column([content]).fill().into(),
    ])
    .gap(8.0)
    .fill()
    .into()
}

fn list_page(icons: &Icons, h: Handle<Ui>) -> Element {
    let server = store::server();
    let list_icons = icons.clone();
    let list = stream_builder(
        server.clone(),
        move |_| poll(move || get::<Vec<Facility>>(&server, "/api/facilities")),
        move |snap: &Loaded<Vec<Facility>>| -> Element {
            let icons = &list_icons;
            match snap.data.get() {
                None => loading(),
                Some(Err(e)) => offline(icons, e, h),
                Some(Ok(Fetched { data: all, offline })) => {
                    let section = |title: &str, sauna: bool| -> Vec<Element> {
                        let mut fs: Vec<&Facility> =
                            all.iter().filter(|f| f.sauna() == sauna).collect();
                        fs.sort_by_key(|f| (f.now.is_none(), f.name.clone()));
                        let rows = fs.into_iter().map(|f| facility_row(icons, f, h));
                        std::iter::once(
                            text(title).size(14.0).color(Role::Muted).padding_top(12.0).into(),
                        )
                        .chain(rows)
                        .collect()
                    };
                    let mut items = section("Hallenbäder", false);
                    items.extend(section("Saunen", true));
                    let list = scroll(column(items).gap(4.0)).fill().into();
                    with_banner(icons, offline, list)
                }
            }
        },
    );
    let title = row([
        heading("Bäder Innsbruck").into(),
        spacer().grow(1.0).into(),
        icon_button(&icons.settings).on_click(move |cx| open_settings(cx, h)).into(),
    ])
    .align(AlignItems::CENTER)
    .grow(1.0);
    page(title).child(list.fill()).into()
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
        cx.update(h, move |ui: &mut Ui| ui.screen = Screen::Detail(f));
    })
    .into()
}

fn detail_page(icons: &Icons, f: &Facility, range: usize, h: Handle<Ui>) -> Element {
    let icons = icons.clone();
    let server = store::server();
    let path = format!("/api/history/{}?days={HISTORY_DAYS}", f.id);
    let charts = stream_builder(
        (server.clone(), path.clone()),
        move |_| poll(move || get::<Vec<Point>>(&server, &path)),
        move |snap: &Loaded<Vec<Point>>| -> Element {
            match snap.data.get() {
                None => loading(),
                Some(Err(e)) => offline(&icons, e, h),
                Some(Ok(f)) => with_banner(&icons, &f.offline, charts(&f.data, range)),
            }
        },
    );
    page(heading(f.name.clone()))
        .back(move |cx| cx.update(h, |ui: &mut Ui| ui.screen = Screen::List))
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

/// The server can't be reached and nothing is saved to show instead.
fn offline(icons: &Icons, e: &str, h: Handle<Ui>) -> Element {
    column([
        icon(&icons.offline).size(48.0).color(Role::Muted).into(),
        text("Server nicht erreichbar, neuer Versuch…").into(),
        text(format!("{}: {e}", store::server())).size(12.0).color(Role::Muted).into(),
        button(text("Einstellungen")).on_click(move |cx| open_settings(cx, h)).into(),
    ])
    .gap(8.0)
    .padding(24.0)
    .align(AlignItems::CENTER)
    .into()
}

fn settings_page(ui: &Ui, h: Handle<Ui>) -> Element {
    let save = move |cx: &mut EventCx| {
        cx.update(h, |ui: &mut Ui| match store::set_server(&ui.draft) {
            Ok(_) => ui.screen = Screen::List,
            Err(e) => ui.error = Some(e),
        })
    };
    let error: Element = match &ui.error {
        Some(e) => text(e.clone()).size(13.0).color(Color::hex(0xd64545)).into(),
        None => spacer().into(),
    };
    page(heading("Einstellungen"))
        .back(move |cx| cx.update(h, |ui: &mut Ui| ui.screen = Screen::List))
        .child(
            column([
                text("Server").size(14.0).color(Role::Muted).into(),
                text_input(ui.draft.clone())
                    .placeholder(API)
                    .on_change(move |cx, s| cx.update(h, move |ui: &mut Ui| ui.draft = s))
                    .on_submit(save)
                    .into(),
                error,
                text("Die Adresse von baeder-server, z. B. http://192.168.1.10:8080. Ohne Verbindung zeigt die App die zuletzt geladenen Daten.")
                    .size(13.0)
                    .color(Role::Muted)
                    .into(),
                row([
                    button(text("Speichern")).on_click(save).into(),
                    button(text("Standard").color(Role::Ink))
                        .color(Role::Surface)
                        .on_click(move |cx| cx.update(h, |ui: &mut Ui| ui.draft = API.into()))
                        .into(),
                ])
                .gap(12.0)
                .into(),
            ])
            .gap(8.0)
            .padding_top(12.0),
        )
        .into()
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: dfui_android_glue::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default().with_max_level(log::LevelFilter::Info),
    );
    if let Some(dir) = app.internal_data_path() {
        store::init(dir);
    }
    dfui_android_glue::run(Baeder::new(), app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falls_back_to_the_saved_answer() {
        let dir = std::env::temp_dir().join(format!("baeder-test-{}", std::process::id()));
        store::init(dir.clone());
        assert_eq!(store::normalize(" 192.168.1.10:8080/ ").unwrap(), "http://192.168.1.10:8080");
        assert!(store::normalize("not an address").is_err());

        // Nothing listens on port 9 of localhost.
        let down = "http://127.0.0.1:9";
        assert!(get::<Vec<u8>>(down, "/x").is_err());
        store::save("/x", "[1,2]");
        let f = get::<Vec<u8>>(down, "/x").unwrap();
        assert_eq!(f.data, [1, 2]);
        assert!(f.offline.is_some());
        let _ = std::fs::remove_dir_all(dir);
    }
}
