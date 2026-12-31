use std::fs;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use crate::mock::DeviceMockController;
use crate::types::{AmbientLightReading, BarometerReading, CompassReading, ImuReading};

use super::geolocation::probe_os_geolocation;

/// Probes host magnetometer / compass hardware (returns mock override first if active).
pub fn probe_os_compass() -> Option<CompassReading> {
    let mock = DeviceMockController::new().compass();
    if mock.available {
        return Some(mock);
    }
    #[cfg(target_os = "linux")]
    {
        probe_linux_iio_compass_in_dir(Path::new("/sys/bus/iio/devices"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Probes host 6-DoF IMU (accelerometer + gyroscope) hardware (returns mock override first if active).
pub fn probe_os_imu() -> Option<ImuReading> {
    let mock = DeviceMockController::new().imu();
    if mock.available {
        return Some(mock);
    }
    #[cfg(target_os = "linux")]
    {
        probe_linux_iio_imu_in_dir(Path::new("/sys/bus/iio/devices"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Probes host barometric pressure sensor (returns mock override first if active).
pub fn probe_os_barometer() -> Option<BarometerReading> {
    let mock = DeviceMockController::new().barometer();
    if mock.available {
        return Some(mock);
    }
    #[cfg(target_os = "linux")]
    {
        probe_linux_iio_barometer_in_dir(Path::new("/sys/bus/iio/devices"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Probes host ambient light sensor (returns mock override first if active).
pub fn probe_os_ambient_light() -> Option<AmbientLightReading> {
    let mock = DeviceMockController::new().ambient_light();
    if mock.available {
        return Some(mock);
    }
    #[cfg(target_os = "linux")]
    {
        probe_linux_iio_ambient_light_in_dir(Path::new("/sys/bus/iio/devices"))
            .or_else(probe_linux_applesmc_light)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Refreshes geolocation + all hardware sensor reactive signals from live OS probes.
/// Returns `true` if at least one live sensor or geolocation fix was updated.
pub fn refresh_sensors_from_hardware(allow_ip_fallback: bool) -> bool {
    let mock = DeviceMockController::new();
    let mut any = false;
    if let Some(geo) = probe_os_geolocation(allow_ip_fallback) {
        mock.set_geolocation(geo);
        any = true;
    }
    if let Some(c) = probe_os_compass() {
        mock.set_compass(c);
        any = true;
    }
    if let Some(imu) = probe_os_imu() {
        mock.set_imu(imu);
        any = true;
    }
    if let Some(baro) = probe_os_barometer() {
        mock.set_barometer(baro);
        any = true;
    }
    if let Some(als) = probe_os_ambient_light() {
        mock.set_ambient_light(als);
        any = true;
    }
    any
}

// ---------------------------------------------------------------------------
// Linux IIO Sysfs Parsers (Directory-Injectable for 100% Deterministic Testing)
// ---------------------------------------------------------------------------

fn read_f32_file(path: &Path) -> Option<f32> {
    fs::read_to_string(path)
        .ok()?
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
}

fn iter_iio_device_dirs(root: &Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut dirs: Vec<std::path::PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("iio:device") || n.starts_with("iio_device"))
        })
        .collect();
    dirs.sort();
    dirs
}

/// Parses a Linux IIO magnetometer/compass from `iio_root` (typically `/sys/bus/iio/devices`).
///
/// Linux IIO magnetometers expose `in_magn_{x,y,z}_raw` with `in_magn_scale` in Gauss
/// (`1 Gauss = 100 uT`) or `in_rot_from_north_magnetic_tilt_comp_raw` + scale in degrees.
pub fn probe_linux_iio_compass_in_dir(iio_root: &Path) -> Option<CompassReading> {
    for dev in iter_iio_device_dirs(iio_root) {
        if let Some(raw_hdg) = read_f32_file(&dev.join("in_rot_from_north_magnetic_tilt_comp_raw"))
        {
            let scale = read_f32_file(&dev.join("in_rot_from_north_magnetic_tilt_comp_scale"))
                .unwrap_or(1.0);
            let hdg = (raw_hdg * scale).rem_euclid(360.0);
            return Some(CompassReading {
                available: true,
                magnetic_heading_deg: hdg,
                true_heading_deg: hdg,
                heading_accuracy_deg: 5.0,
                magnetic_field_ut: [0.0; 3],
            });
        }

        let Some(rx) = read_f32_file(&dev.join("in_magn_x_raw")) else {
            continue;
        };
        let Some(ry) = read_f32_file(&dev.join("in_magn_y_raw")) else {
            continue;
        };
        let Some(rz) = read_f32_file(&dev.join("in_magn_z_raw")) else {
            continue;
        };
        // Linux IIO scale converts raw -> Gauss; multiply by 100.0 for microteslas (uT).
        let scale = read_f32_file(&dev.join("in_magn_scale")).unwrap_or(0.001);
        let mag_ut = [rx * scale * 100.0, ry * scale * 100.0, rz * scale * 100.0];
        return Some(CompassReading::from_magnetic_field_ut(mag_ut, 0.0));
    }
    None
}

/// Parses a Linux IIO accelerometer + optional gyroscope from `iio_root` (typically `/sys/bus/iio/devices`).
pub fn probe_linux_iio_imu_in_dir(iio_root: &Path) -> Option<ImuReading> {
    let mut accel: Option<[f32; 3]> = None;
    let mut gyro: Option<[f32; 3]> = None;

    for dev in iter_iio_device_dirs(iio_root) {
        if accel.is_none() {
            if let (Some(ax), Some(ay), Some(az)) = (
                read_f32_file(&dev.join("in_accel_x_raw")),
                read_f32_file(&dev.join("in_accel_y_raw")),
                read_f32_file(&dev.join("in_accel_z_raw")),
            ) {
                let scale = read_f32_file(&dev.join("in_accel_scale")).unwrap_or(1.0);
                accel = Some([ax * scale, ay * scale, az * scale]);
            }
        }
        if gyro.is_none() {
            if let (Some(gx), Some(gy), Some(gz)) = (
                read_f32_file(&dev.join("in_anglvel_x_raw")),
                read_f32_file(&dev.join("in_anglvel_y_raw")),
                read_f32_file(&dev.join("in_anglvel_z_raw")),
            ) {
                let scale = read_f32_file(&dev.join("in_anglvel_scale")).unwrap_or(1.0);
                gyro = Some([gx * scale, gy * scale, gz * scale]);
            }
        }
    }

    match (accel, gyro) {
        (Some(a), Some(g)) => Some(ImuReading::from_accel_gyro(a, g)),
        (Some(a), None) => Some(ImuReading::from_accel_gyro(a, [0.0; 3])),
        (None, Some(g)) => Some(ImuReading::from_accel_gyro([0.0, 0.0, 9.80665], g)),
        (None, None) => None,
    }
}

/// Parses a Linux IIO barometric pressure sensor from `iio_root` (`in_pressure_input` or
/// `in_pressure_raw * in_pressure_scale` in kPa -> hPa via `* 10.0`).
pub fn probe_linux_iio_barometer_in_dir(iio_root: &Path) -> Option<BarometerReading> {
    for dev in iter_iio_device_dirs(iio_root) {
        let kpa = read_f32_file(&dev.join("in_pressure_input")).or_else(|| {
            let raw = read_f32_file(&dev.join("in_pressure_raw"))?;
            let scale = read_f32_file(&dev.join("in_pressure_scale")).unwrap_or(1.0);
            Some(raw * scale)
        });
        if let Some(p_kpa) = kpa {
            // IIO pressure units are kPa; 1 kPa = 10 hPa. Guard against drivers already reporting Pa/hPa.
            let hpa = if p_kpa > 2000.0 {
                p_kpa / 100.0
            } else if p_kpa > 200.0 {
                p_kpa
            } else {
                p_kpa * 10.0
            };
            let temp_c = read_f32_file(&dev.join("in_temp_input"))
                .map(|milli_c| {
                    if milli_c.abs() > 200.0 {
                        milli_c / 1000.0
                    } else {
                        milli_c
                    }
                })
                .or_else(|| {
                    let raw = read_f32_file(&dev.join("in_temp_raw"))?;
                    let scale = read_f32_file(&dev.join("in_temp_scale")).unwrap_or(1.0);
                    let offset = read_f32_file(&dev.join("in_temp_offset")).unwrap_or(0.0);
                    let v = (raw + offset) * scale;
                    Some(if v.abs() > 200.0 { v / 1000.0 } else { v })
                });
            return Some(BarometerReading::from_hpa(hpa, temp_c));
        }
    }
    None
}

/// Parses a Linux IIO ambient light sensor (`in_illuminance_input` or `in_illuminance_raw * scale`).
pub fn probe_linux_iio_ambient_light_in_dir(iio_root: &Path) -> Option<AmbientLightReading> {
    for dev in iter_iio_device_dirs(iio_root) {
        if let Some(lux) = read_f32_file(&dev.join("in_illuminance_input")) {
            return Some(AmbientLightReading::from_lux(lux));
        }
        if let Some(raw) = read_f32_file(&dev.join("in_illuminance_raw")) {
            let scale = read_f32_file(&dev.join("in_illuminance_scale")).unwrap_or(1.0);
            return Some(AmbientLightReading::from_lux(raw * scale));
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn probe_linux_applesmc_light() -> Option<AmbientLightReading> {
    let raw = fs::read_to_string("/sys/devices/platform/applesmc.768/light").ok()?;
    // Format: "(left,right)" e.g. "(120,118)"
    let trimmed = raw.trim().trim_start_matches('(').trim_end_matches(')');
    let first = trimmed.split(',').next()?.trim().parse::<f32>().ok()?;
    Some(AmbientLightReading::from_lux(first))
}

// ---------------------------------------------------------------------------
// Phase 8 Expanded Hardware Sensor Probes & Cycle-Free Provider Bridges
// ---------------------------------------------------------------------------

use crate::types::{
    AmbientSplReading, HeartRateReading, HingeAngleReading, PedometerReading, ProximityReading,
    RadioSignalReading,
};

type AmbientSplProviderFn = fn() -> Option<f32>;
type HeartRateProviderFn = fn() -> Option<u16>;

static AMBIENT_SPL_PROVIDER: OnceLock<Mutex<Option<AmbientSplProviderFn>>> = OnceLock::new();
static HEART_RATE_PROVIDER: OnceLock<Mutex<Option<HeartRateProviderFn>>> = OnceLock::new();

/// Registers a cycle-free process-wide ambient SPL (`dBA`) provider (e.g., `strata_audio::latest_ambient_spl_dba`).
pub fn register_ambient_spl_provider(provider: Option<AmbientSplProviderFn>) {
    let slot = AMBIENT_SPL_PROVIDER.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = slot.lock() {
        *guard = provider;
    }
}

/// Registers a cycle-free process-wide heart-rate BPM provider (e.g., `strata_hardware::latest_ble_heart_rate_bpm`).
pub fn register_heart_rate_provider(provider: Option<HeartRateProviderFn>) {
    let slot = HEART_RATE_PROVIDER.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = slot.lock() {
        *guard = provider;
    }
}

/// Probes ambient SPL (`dBA`) via mock override or registered audio provider.
pub fn probe_os_ambient_spl() -> Option<AmbientSplReading> {
    let mock = DeviceMockController::new().ambient_spl();
    if mock.available {
        return Some(mock);
    }
    let provider = AMBIENT_SPL_PROVIDER
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()
        .and_then(|g| *g);
    let dba = provider?()?;
    Some(AmbientSplReading::from_dba(dba))
}

/// Probes heart-rate BPM via mock override or registered BLE/wearable provider.
pub fn probe_os_heart_rate() -> Option<HeartRateReading> {
    let mock = DeviceMockController::new().heart_rate();
    if mock.available {
        return Some(mock);
    }
    let provider = HEART_RATE_PROVIDER
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()
        .and_then(|g| *g);
    let bpm = provider?()?;
    Some(HeartRateReading {
        available: true,
        bpm,
        sensor_contact: true,
    })
}

/// Parses a Linux IIO proximity sensor (`in_proximity_raw` / `in_proximity_input`) in `iio_root`.
pub fn probe_linux_iio_proximity_in_dir(iio_root: &Path) -> Option<ProximityReading> {
    for dev in iter_iio_device_dirs(iio_root) {
        if let Some(raw) = read_f32_file(&dev.join("in_proximity_raw"))
            .or_else(|| read_f32_file(&dev.join("in_proximity_input")))
        {
            let scale = read_f32_file(&dev.join("in_proximity_scale")).unwrap_or(1.0);
            let val = (raw * scale).max(0.0);
            // IIO proximity values vary by chip; treat small cm distances (< 5 cm) or high raw counts as near.
            let is_near = val <= 5.0;
            return Some(ProximityReading {
                available: true,
                is_near,
                distance_cm: val,
            });
        }
    }
    None
}

/// Parses a Linux IIO hinge/lid angle sensor (`in_angl_raw` * `in_angl_scale`) in `iio_root`.
pub fn probe_linux_iio_hinge_angle_in_dir(iio_root: &Path) -> Option<HingeAngleReading> {
    for dev in iter_iio_device_dirs(iio_root) {
        if let Some(raw) = read_f32_file(&dev.join("in_angl_raw"))
            .or_else(|| read_f32_file(&dev.join("in_angl0_raw")))
        {
            let scale = read_f32_file(&dev.join("in_angl_scale")).unwrap_or(1.0);
            let rad_or_deg = raw * scale;
            // IIO reports angles in radians when scale < 0.05; convert radians to degrees cleanly.
            let deg = if scale < 0.05 && rad_or_deg.abs() <= std::f32::consts::TAU + 0.1 {
                rad_or_deg.to_degrees()
            } else {
                rad_or_deg
            };
            return Some(HingeAngleReading::from_degrees(deg));
        }
    }
    None
}

/// Parses a Linux IIO step counter / pedometer (`in_steps_input`) in `iio_root`.
pub fn probe_linux_iio_pedometer_in_dir(iio_root: &Path) -> Option<PedometerReading> {
    for dev in iter_iio_device_dirs(iio_root) {
        if let Some(steps_f) = read_f32_file(&dev.join("in_steps_input")) {
            return Some(PedometerReading {
                available: true,
                steps: steps_f.max(0.0) as u64,
                cadence_spm: 0.0,
            });
        }
    }
    None
}

/// Parses Linux `/proc/net/wireless` content into a [`RadioSignalReading`].
pub fn parse_proc_net_wireless(content: &str) -> Option<RadioSignalReading> {
    for line in content.lines().skip(2) {
        let trimmed = line.trim();
        let Some((iface, rest)) = trimmed.split_once(':') else {
            continue;
        };
        let cols: Vec<&str> = rest.split_whitespace().collect();
        if cols.len() >= 3 {
            // Columns: status, link quality (0..70), signal level (dBm, often negative with trailing '.')
            let link_raw: f32 = cols[1].trim_end_matches('.').parse().ok()?;
            let level_raw: f32 = cols[2].trim_end_matches('.').parse().ok()?;
            let rssi_dbm = if level_raw > 0.0 && level_raw <= 255.0 {
                (level_raw as i32) - 256
            } else {
                level_raw.round() as i32
            };
            let quality_pct = ((link_raw / 70.0) * 100.0).clamp(0.0, 100.0);
            return Some(RadioSignalReading {
                available: true,
                wifi_interface: Some(iface.trim().to_string()),
                wifi_rssi_dbm: Some(rssi_dbm),
                wifi_link_quality_pct: Some(quality_pct),
                cellular_rssi_dbm: None,
            });
        }
    }
    None
}

/// Probes host Wi-Fi RSSI & radio signal strength (mock override -> `/proc/net/wireless` on Linux).
pub fn probe_os_radio_signal() -> Option<RadioSignalReading> {
    let mock = DeviceMockController::new().radio_signal();
    if mock.available {
        return Some(mock);
    }
    #[cfg(target_os = "linux")]
    if let Ok(text) = fs::read_to_string("/proc/net/wireless") {
        if let Some(r) = parse_proc_net_wireless(&text) {
            return Some(r);
        }
    }
    None
}

/// Probes host proximity sensor via mock override or Linux IIO sysfs.
pub fn probe_os_proximity() -> Option<ProximityReading> {
    let mock = DeviceMockController::new().proximity();
    if mock.available {
        return Some(mock);
    }
    #[cfg(target_os = "linux")]
    if let Some(r) = probe_linux_iio_proximity_in_dir(Path::new("/sys/bus/iio/devices")) {
        return Some(r);
    }
    None
}

/// Probes host foldable / laptop lid hinge angle via mock override, Linux IIO, or ACPI lid state.
pub fn probe_os_hinge_angle() -> Option<HingeAngleReading> {
    let mock = DeviceMockController::new().hinge_angle();
    if mock.available {
        return Some(mock);
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(r) = probe_linux_iio_hinge_angle_in_dir(Path::new("/sys/bus/iio/devices")) {
            return Some(r);
        }
        if let Ok(entries) = fs::read_dir("/proc/acpi/button/lid") {
            for entry in entries.flatten() {
                if let Ok(txt) = fs::read_to_string(entry.path().join("state")) {
                    if txt.contains("closed") {
                        return Some(HingeAngleReading::from_degrees(0.0));
                    } else if txt.contains("open") {
                        return Some(HingeAngleReading::from_degrees(115.0));
                    }
                }
            }
        }
    }
    None
}

/// Probes host hardware pedometer via mock override or Linux IIO sysfs.
pub fn probe_os_pedometer() -> Option<PedometerReading> {
    let mock = DeviceMockController::new().pedometer();
    if mock.available {
        return Some(mock);
    }
    #[cfg(target_os = "linux")]
    if let Some(r) = probe_linux_iio_pedometer_in_dir(Path::new("/sys/bus/iio/devices")) {
        return Some(r);
    }
    None
}
