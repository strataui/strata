//! Cross-platform OS Geolocation/GPS and Hardware Sensor probes.
//!
//! Resolution order for [`probe_os_geolocation`]:
//! 1. [`DeviceMockController`] mock override (`source == GeolocationSource::MockOverride`)
//! 2. `STRATA_GEO_LAT_LON="lat,lon[,alt_m,accuracy_m]"` deterministic environment override
//! 3. Native OS geolocation / GPS backends:
//!    - **Linux**: `gpsd` local JSON daemon (`127.0.0.1:2947`), NMEA-0183 serial GPS
//!      (`STRATA_GPS_DEVICE` or `/dev/ttyACM*` / `/dev/ttyUSB*`), GeoClue2 D-Bus
//!      (`org.freedesktop.GeoClue2`), and XDG Desktop Portal Location (`org.freedesktop.portal.Location`)
//!    - **macOS**: CoreLocation location services probe
//!    - **Windows**: WinRT `Windows.Devices.Geolocation.Geolocator`
//! 4. Optional cached HTTPS GeoIP fallback (`allow_ip_fallback == true`, skipped if
//!    `STRATA_GEO_DISABLE_IP_FALLBACK=1` or `STRATA_EARTH_OFFLINE=1`).
//!
//! Hardware sensor probes (`probe_os_compass`, `probe_os_imu`, `probe_os_barometer`,
//! `probe_os_ambient_light`) read Linux IIO sysfs (`/sys/bus/iio/devices/iio:device*`),
//! macOS IOKit / SMC, and Windows Sensor API with clean mock overrides and directory-injectable
//! parsers for deterministic cross-platform testing.


mod geolocation;
mod hardware;

pub use geolocation::*;
pub use hardware::*;
