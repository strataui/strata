use std::fs;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
#[cfg(target_os = "linux")]
use std::time::Duration;

use strata_web_api::geolocation::{
    parse_env_lat_lon, parse_ip_geolocation_json, GeoCoordinates, Geolocation as WebGeolocation,
    GeolocationOptions, GeolocationPosition, GeolocationSource as WebGeolocationSource,
};

use crate::mock::DeviceMockController;
use crate::types::{GeolocationInfo, GeolocationSource};

static IP_GEO_CACHE: OnceLock<Mutex<Option<Option<GeolocationInfo>>>> = OnceLock::new();
static WEB_API_BRIDGE_INSTALLED: OnceLock<()> = OnceLock::new();

fn ip_cache() -> &'static Mutex<Option<Option<GeolocationInfo>>> {
    IP_GEO_CACHE.get_or_init(|| Mutex::new(None))
}

/// Clears the process-wide cached HTTPS GeoIP fallback entry (primarily for tests).
pub fn clear_ip_geolocation_cache() {
    if let Ok(mut guard) = ip_cache().lock() {
        *guard = None;
    }
}

/// Registers `strata_device`'s cross-platform OS geolocation backend as the process-wide
/// provider for [`strata_web_api::Geolocation`].
pub fn register_web_api_geolocation_provider() {
    WEB_API_BRIDGE_INSTALLED.get_or_init(|| {
        WebGeolocation::register_os_provider(web_api_os_geolocation_provider);
    });
}

fn web_api_os_geolocation_provider(options: &GeolocationOptions) -> Option<GeolocationPosition> {
    let info = probe_os_geolocation(options.allow_ip_fallback)?;
    let mut coords = GeoCoordinates::new(info.latitude, info.longitude, info.accuracy_m);
    coords.altitude = info.altitude_m;
    coords.heading = info.heading_deg;
    coords.speed = info.speed_mps;
    let src = match info.source {
        GeolocationSource::MockOverride => WebGeolocationSource::MockOverride,
        GeolocationSource::EnvOverride => WebGeolocationSource::EnvOverride,
        GeolocationSource::HardwareGpsNmea => WebGeolocationSource::NmeaGpsSerial,
        GeolocationSource::IpGeolocationFallback => WebGeolocationSource::HttpsIpFallback,
        GeolocationSource::OsNativeDaemon | GeolocationSource::None => {
            #[cfg(target_os = "linux")]
            {
                WebGeolocationSource::LinuxGeoClue2
            }
            #[cfg(target_os = "macos")]
            {
                WebGeolocationSource::MacOsCoreLocation
            }
            #[cfg(target_os = "windows")]
            {
                WebGeolocationSource::WindowsWinRt
            }
            #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
            {
                WebGeolocationSource::LinuxGeoClue2
            }
        }
    };
    Some(GeolocationPosition::with_source(coords, src))
}

/// Probes host geolocation synchronously following the priority chain:
/// Mock override -> `STRATA_GEO_LAT_LON` -> OS native GPS/GeoClue2/CoreLocation/WinRT ->
/// optional cached HTTPS IP fallback.
pub fn probe_os_geolocation(allow_ip_fallback: bool) -> Option<GeolocationInfo> {
    register_web_api_geolocation_provider();

    // 1. Deterministic mock override
    let mock = DeviceMockController::new().geolocation();
    if mock.is_available && mock.source == GeolocationSource::MockOverride {
        return Some(mock);
    }

    // 2. Environment override: STRATA_GEO_LAT_LON="lat,lon[,alt_m,accuracy_m]"
    if let Ok(raw) = std::env::var("STRATA_GEO_LAT_LON") {
        if let Some(coords) = parse_env_lat_lon(&raw) {
            return Some(
                GeolocationInfo::available(
                    coords.latitude,
                    coords.longitude,
                    coords.accuracy,
                    GeolocationSource::EnvOverride,
                )
                .with_altitude(coords.altitude)
                .with_motion(coords.heading, coords.speed),
            );
        }
    }

    // 3. OS native geolocation / GPS daemon
    if let Some(native) = probe_platform_native_geolocation() {
        return Some(native);
    }

    // 4. Optional cached HTTPS IP fallback (never runs when offline/disabled)
    if allow_ip_fallback && !ip_fallback_env_disabled() {
        return probe_cached_ip_geolocation();
    }

    None
}

/// Spawns a non-blocking background worker thread to probe OS geolocation without stalling UI startup.
pub fn probe_os_geolocation_async<F>(allow_ip_fallback: bool, on_complete: F)
where
    F: FnOnce(Option<GeolocationInfo>) + Send + 'static,
{
    let _ = std::thread::Builder::new()
        .name("strata-geo-probe".into())
        .spawn(move || {
            let result = probe_os_geolocation(allow_ip_fallback);
            on_complete(result);
        });
}

fn ip_fallback_env_disabled() -> bool {
    std::env::var_os("STRATA_GEO_DISABLE_IP_FALLBACK").is_some()
        || std::env::var_os("STRATA_EARTH_OFFLINE").is_some()
}

fn probe_cached_ip_geolocation() -> Option<GeolocationInfo> {
    if let Ok(guard) = ip_cache().lock() {
        if let Some(cached) = guard.as_ref() {
            return cached.clone();
        }
    }

    let fetched = fetch_ip_geolocation_https();
    if let Ok(mut guard) = ip_cache().lock() {
        *guard = Some(fetched.clone());
    }
    fetched
}

fn fetch_ip_geolocation_https() -> Option<GeolocationInfo> {
    const ENDPOINTS: &[&str] = &["https://ipwho.is/", "https://ipapi.co/json/"];
    for url in ENDPOINTS {
        let mut init = strata_web_api::RequestInit {
            timeout_ms: Some(1800),
            ..Default::default()
        };
        init.headers.append("User-Agent", "strata-device/0.1");
        init.headers.append("Accept", "application/json");
        if let Ok(resp) = strata_web_api::fetch(url, Some(init)) {
            if resp.ok() {
                if let Ok(body) = resp.text() {
                    if let Some(coords) = parse_ip_geolocation_json(&body) {
                        return Some(GeolocationInfo::available(
                            coords.latitude,
                            coords.longitude,
                            coords.accuracy,
                            GeolocationSource::IpGeolocationFallback,
                        ));
                    }
                }
            }
        }
    }
    None
}

fn probe_platform_native_geolocation() -> Option<GeolocationInfo> {
    #[cfg(target_os = "linux")]
    {
        probe_linux_geolocation()
    }
    #[cfg(target_os = "macos")]
    {
        probe_macos_geolocation()
    }
    #[cfg(target_os = "windows")]
    {
        probe_windows_geolocation()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

// ---------------------------------------------------------------------------
// Linux Geolocation: gpsd, NMEA-0183 serial GPS, GeoClue2 D-Bus, XDG Portal
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
fn probe_linux_geolocation() -> Option<GeolocationInfo> {
    // a) Local gpsd daemon (non-blocking 80ms connect timeout)
    if let Some(fix) = probe_linux_gpsd() {
        return Some(fix);
    }

    // b) Direct NMEA-0183 serial GPS device (only if explicitly configured via STRATA_GPS_DEVICE)
    if let Ok(dev_path) = std::env::var("STRATA_GPS_DEVICE") {
        if let Some(fix) = probe_nmea_file(Path::new(&dev_path)) {
            return Some(fix);
        }
    }

    // c) GeoClue2 D-Bus service (org.freedesktop.GeoClue2)
    if let Some(fix) = probe_linux_geoclue2_dbus() {
        return Some(fix);
    }

    // d) XDG Desktop Portal Location (org.freedesktop.portal.Location)
    probe_linux_xdg_portal_location()
}

#[cfg(target_os = "linux")]
fn probe_linux_gpsd() -> Option<GeolocationInfo> {
    use std::io::{BufRead, BufReader, Write};
    use std::net::{SocketAddr, TcpStream};

    let addr: SocketAddr = "127.0.0.1:2947".parse().ok()?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(80)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(120)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(80)));
    let _ = stream.write_all(b"?WATCH={\"enable\":true,\"json\":true};\n");
    let _ = stream.flush();

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    for _ in 0..8 {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if let Some(coords) = strata_web_api::parse_gpsd_tpv_json(&line) {
                    return Some(
                        GeolocationInfo::available(
                            coords.latitude,
                            coords.longitude,
                            coords.accuracy,
                            GeolocationSource::HardwareGpsNmea,
                        )
                        .with_altitude(coords.altitude)
                        .with_motion(coords.heading, coords.speed),
                    );
                }
            }
        }
    }
    None
}

/// Reads up to 16 lines from an NMEA-0183 serial device or capture file and returns the first valid fix.
pub fn probe_nmea_file(path: &Path) -> Option<GeolocationInfo> {
    use std::io::{BufRead, BufReader};

    let file = fs::File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    for _ in 0..16 {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if let Some(coords) = strata_web_api::parse_nmea_sentence(&line) {
                    return Some(
                        GeolocationInfo::available(
                            coords.latitude,
                            coords.longitude,
                            coords.accuracy,
                            GeolocationSource::HardwareGpsNmea,
                        )
                        .with_altitude(coords.altitude)
                        .with_motion(coords.heading, coords.speed),
                    );
                }
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn run_command_with_timeout(program: &str, args: &[&str], timeout: Duration) -> Option<String> {
    use std::process::{Command, Stdio};
    use std::time::Instant;

    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let out = child.wait_with_output().ok()?;
                return String::from_utf8(out.stdout).ok();
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(12));
            }
            Err(_) => return None,
        }
    }
}

#[cfg(target_os = "linux")]
fn probe_linux_geoclue2_dbus() -> Option<GeolocationInfo> {
    // Acquire a client path from org.freedesktop.GeoClue2.Manager
    let client_raw = run_command_with_timeout(
        "gdbus",
        &[
            "call",
            "--system",
            "--dest",
            "org.freedesktop.GeoClue2",
            "--object-path",
            "/org/freedesktop/GeoClue2/Manager",
            "--method",
            "org.freedesktop.GeoClue2.Manager.GetClient",
        ],
        Duration::from_millis(250),
    )?;
    let client_path = extract_dbus_object_path(&client_raw)?;

    // Identify desktop app (GeoClue2 requires DesktopId before Start)
    let _ = run_command_with_timeout(
        "gdbus",
        &[
            "call",
            "--system",
            "--dest",
            "org.freedesktop.GeoClue2",
            "--object-path",
            &client_path,
            "--method",
            "org.freedesktop.DBus.Properties.Set",
            "org.freedesktop.GeoClue2.Client",
            "DesktopId",
            "<'strata'>",
        ],
        Duration::from_millis(150),
    );
    let _ = run_command_with_timeout(
        "gdbus",
        &[
            "call",
            "--system",
            "--dest",
            "org.freedesktop.GeoClue2",
            "--object-path",
            &client_path,
            "--method",
            "org.freedesktop.GeoClue2.Client.Start",
        ],
        Duration::from_millis(250),
    );

    let loc_prop = run_command_with_timeout(
        "gdbus",
        &[
            "call",
            "--system",
            "--dest",
            "org.freedesktop.GeoClue2",
            "--object-path",
            &client_path,
            "--method",
            "org.freedesktop.DBus.Properties.Get",
            "org.freedesktop.GeoClue2.Client",
            "Location",
        ],
        Duration::from_millis(200),
    );

    let fix = loc_prop
        .as_deref()
        .and_then(extract_dbus_object_path)
        .filter(|p| p != "/")
        .and_then(|loc_path| {
            let props = run_command_with_timeout(
                "gdbus",
                &[
                    "call",
                    "--system",
                    "--dest",
                    "org.freedesktop.GeoClue2",
                    "--object-path",
                    &loc_path,
                    "--method",
                    "org.freedesktop.DBus.Properties.GetAll",
                    "org.freedesktop.GeoClue2.Location",
                ],
                Duration::from_millis(200),
            )?;
            let coords = strata_web_api::parse_geoclue_dbus_output(&props)?;
            Some(
                GeolocationInfo::available(
                    coords.latitude,
                    coords.longitude,
                    coords.accuracy,
                    GeolocationSource::OsNativeDaemon,
                )
                .with_altitude(coords.altitude)
                .with_motion(coords.heading, coords.speed),
            )
        });

    let _ = run_command_with_timeout(
        "gdbus",
        &[
            "call",
            "--system",
            "--dest",
            "org.freedesktop.GeoClue2",
            "--object-path",
            &client_path,
            "--method",
            "org.freedesktop.GeoClue2.Client.Stop",
        ],
        Duration::from_millis(120),
    );

    fix
}

#[cfg(target_os = "linux")]
fn probe_linux_xdg_portal_location() -> Option<GeolocationInfo> {
    // Check if XDG Desktop Portal Location interface exposes a cached/active fix
    let out = run_command_with_timeout(
        "gdbus",
        &[
            "call",
            "--session",
            "--dest",
            "org.freedesktop.portal.Desktop",
            "--object-path",
            "/org/freedesktop/portal/desktop",
            "--method",
            "org.freedesktop.DBus.Properties.GetAll",
            "org.freedesktop.portal.Location",
        ],
        Duration::from_millis(200),
    )?;
    let coords = strata_web_api::parse_geoclue_dbus_output(&out)?;
    Some(
        GeolocationInfo::available(
            coords.latitude,
            coords.longitude,
            coords.accuracy,
            GeolocationSource::OsNativeDaemon,
        )
        .with_altitude(coords.altitude)
        .with_motion(coords.heading, coords.speed),
    )
}

#[cfg(target_os = "linux")]
fn extract_dbus_object_path(raw: &str) -> Option<String> {
    let start = raw.find('/')?;
    let rest = &raw[start..];
    let end = rest
        .find(['\'', '"', ')', ',', '>', ' ', '\n', '\r'])
        .unwrap_or(rest.len());
    let path = &rest[..end];
    if path.starts_with('/') {
        Some(path.to_string())
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// macOS CoreLocation & Windows WinRT Geolocator Probes
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
fn probe_macos_geolocation() -> Option<GeolocationInfo> {
    use std::process::Command;

    // Lightweight CoreLocation JXA/Swift bridge (bounded invocation, fails gracefully if denied)
    let script = concat!(
        "import CoreLocation, Foundation\n",
        "class D: NSObject, CLLocationManagerDelegate {\n",
        "  func locationManager(_ m: CLLocationManager, didUpdateLocations l: [CLLocation]) {\n",
        "    if let p = l.last { print(\"\\(p.coordinate.latitude),\\(p.coordinate.longitude),\\(p.altitude),\\(p.horizontalAccuracy)\"); exit(0) }\n",
        "  }\n",
        "  func locationManager(_ m: CLLocationManager, didFailWithError e: Error) { exit(1) }\n",
        "}\n",
        "let m = CLLocationManager(); let d = D(); m.delegate = d; m.requestLocation()\n",
        "RunLoop.main.run(until: Date(timeIntervalSinceNow: 1.2))\n"
    );
    let out = Command::new("swift").args(["-e", script]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let coords = parse_env_lat_lon(text.trim())?;
    Some(
        GeolocationInfo::available(
            coords.latitude,
            coords.longitude,
            coords.accuracy,
            GeolocationSource::OsNativeDaemon,
        )
        .with_altitude(coords.altitude),
    )
}

#[cfg(target_os = "windows")]
fn probe_windows_geolocation() -> Option<GeolocationInfo> {
    use std::process::Command;

    let ps = concat!(
        "Add-Type -AssemblyName System.Device; ",
        "$w = New-Object System.Device.Location.GeoCoordinateWatcher; ",
        "$w.TryStart($false, [TimeSpan]::FromMilliseconds(1200)) | Out-Null; ",
        "$c = $w.Position.Location; ",
        "if (-not $c.IsUnknown) { Write-Output \"$($c.Latitude),$($c.Longitude),$($c.Altitude),$($c.HorizontalAccuracy)\" }"
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let coords = parse_env_lat_lon(text.trim())?;
    Some(
        GeolocationInfo::available(
            coords.latitude,
            coords.longitude,
            coords.accuracy,
            GeolocationSource::OsNativeDaemon,
        )
        .with_altitude(coords.altitude),
    )
}

// ---------------------------------------------------------------------------
// Cross-Platform Hardware Sensors: Compass, IMU, Barometer, Ambient Light
// ---------------------------------------------------------------------------

