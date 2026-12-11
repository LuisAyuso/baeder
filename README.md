# Bäder Innsbruck

How full Innsbruck's IKB indoor pools and saunas are, now and over time.

- **`server/`** (`baeder-server`): reads IKB's occupancy widget every 15
  minutes, keeps the history and serves it as JSON.
- **`app/`** (`baeder`): an Android app, also running on the desktop, built
  with [dfui](https://crates.io/crates/dfui) and dfui-plot. It lists every
  facility with its current occupancy. Tap one for today against the 30-day
  average, the last 7 or 30 days, and a typical day as a box plot per hour.

## Data source

IKB publishes no API. The page ikb.at/baeder/auslastung embeds
`https://sas.ikb.at/ks/baeder_auslastung.aspx?segment=privat`, an HTML page
with a percentage and a timestamp per facility. `server/src/scrape.rs` parses
it, so a redesign of that page breaks collection: the server then logs
`collect failed` every 15 minutes.

## Server

```sh
cargo run -p baeder-server              # scrape IKB, history in baeder.csv
cargo run -p baeder-server -- --mock    # 30 days of made-up data, no scraping
```

| Variable | Default | |
|---|---|---|
| `BAEDER_ADDR` | `0.0.0.0:8080` | Address to listen on. |
| `BAEDER_DATA` | `baeder.csv` | History file, lines of `id;time;percent`, appended to. |

Times are Innsbruck wall-clock time, as IKB gives them.

- `GET /api/facilities`: every facility with its latest reading; `now` is
  `null` while it's closed.

  ```json
  [{"id":"HBA_Bad","name":"Hallenbad Amraser Straße","now":{"t":"2026-12-11T20:30:00","p":58}}]
  ```

- `GET /api/history/{id}?days=7`: the readings of the last `days` (1 to 366,
  7 by default), oldest first; 404 for an unknown id.

  ```json
  [{"t":"2026-12-11T06:30:00","p":23},{"t":"2026-12-11T06:45:00","p":38}]
  ```

The mock data has daily rush hours and busier weekends, plus the awkward
cases: Tivoli and Baggersee always closed, a two-day gap in Sauna Höttinger
Au 3–4 days ago, Dampfbad Salurner Straße full on Saturdays.

## App

```sh
cargo run -p baeder                     # desktop, talks to 127.0.0.1:8080
```

The server address is set in the settings (the gear in the header); a
scheme-less address like `192.168.1.10:8080` gets `http://`. Until then the
app uses the default from `BAEDER_API` at build time, or without it
`http://127.0.0.1:8080` on the desktop and `http://10.0.2.2:8080` on Android,
which is the host machine from the emulator. The app allows plain HTTP, for a
server on the local network.

The app keeps the last answer to every request. While the server can't be
reached it shows those under a note saying so, and keeps retrying every
10 seconds. Both the address and the saved answers live in the app's
internal storage on Android, and in `$XDG_DATA_HOME/baeder` (or
`~/.local/share/baeder`) on the desktop.

### Android

Set up as in [dfui's Android guide](https://github.com/LuisAyuso/dfui/blob/main/docs/android.md):
the `aarch64-linux-android` target, `cargo-apk`, and the Android SDK with
platform 35 and an NDK.

```sh
export ANDROID_HOME=/opt/android-sdk
export NDK_HOME=$ANDROID_HOME/ndk/<version>
BAEDER_API=http://192.168.1.10:8080 cargo apk run -p baeder --lib --release
```

`--lib` is needed because the crate also has a desktop binary. Release builds
need `CARGO_APK_RELEASE_KEYSTORE` and `CARGO_APK_RELEASE_KEYSTORE_PASSWORD`.

### Icons

The icons are from [Lucide](https://lucide.dev/icons/) (ISC license):
`waves-ladder`, `flame`, `door-closed`, `cloud-off` and `settings` in `app/icons/`, and
`person-swimming` for the launcher icon in `app/launcher.svg`. dfui reads no
SVG, so after changing them regenerate the shapes and the launcher PNG:

```sh
svg2path app/icons/ app/assets/         # from dfui's tools/svg2path
rsvg-convert -w 432 -h 432 app/launcher.svg -o app/res/drawable-xxxhdpi/ic_launcher_fg.png
```

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
```

## License

[MIT](LICENSE). The icons are Lucide's, under the ISC license.
