//! The built-in "motherboard fans" device: the fan headers of the board, driven through its
//! Super-IO chip.
//!
//! The BIOS owns these fans. Nothing is written until the user turns on the `control` setting and
//! gives a header a policy. Before the first write to a header its BIOS state goes to a small
//! file; it is put back when the header is released, and on shutdown or sleep. If the process was
//! killed, the file is still there on the next start and is applied before anything else.

mod calibration;

use calibration::{Action, Calibration, CalibrationFile, HeaderResult};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use zerorgb_api::{MotherboardFan, MotherboardFans, SuperIoSlot};
use zerorgb_core::device::{DeviceId, DeviceInfo, DeviceType, FanChannelInfo};
use zerorgb_core::settings::{DeviceSettings, SettingDescriptor, SettingKind, SettingValue};
use zerorgb_core::transport::TransportInfo;
use zerorgb_core::{
    ClaimPlan, DeviceDriver, DriverFactory, Error, FanCalibration, LightingFrame, OpenedEndpoint,
    Result,
};
use zerorgb_transport::{BoardInfo, FanController};

pub(crate) const PLUGIN_ID: &str = "motherboard";
const CONTROL_SETTING: &str = "control";
const PAUSE_EC_SETTING: &str = "pause_ec";
/// Longest name a header can be given.
const MAX_NAME: u32 = 40;
/// Chips whose fan control somebody has confirmed on a real board.
const VERIFIED_CHIPS: [&str; 1] = ["NCT6798D"];
/// Lowest duty a header is ever set to. Not every fan keeps turning below this.
const MIN_PERCENT: u8 = 20;
/// A fan that stands still this long although it is told to turn has stalled.
const STALL_AFTER: Duration = Duration::from_secs(5);
/// Below this duty a fan may legitimately stand still.
const STALL_MIN_PERCENT: u8 = 30;
/// Report the firmware as fighting us after it replaced our value this many times in a row.
const MAX_OVERRIDDEN: u32 = 3;
/// The bus can be held by a monitoring tool; giving fans back is worth waiting for.
const RELEASE_ATTEMPTS: u32 = 5;

pub(crate) type OpenController = Arc<dyn Fn() -> Result<Box<dyn FanController>> + Send + Sync>;

fn to_duty(percent: u8) -> u8 {
    ((u32::from(percent.min(100)) * 255 + 50) / 100) as u8
}

/// BIOS state of the headers we control, on disk.
#[derive(Debug, Default, Serialize, Deserialize)]
struct SavedFile {
    chip: String,
    /// Header (0-based) -> [`FanController::save`].
    outputs: BTreeMap<usize, Vec<u8>>,
}

fn write_saved(path: &Path, saved: &SavedFile) -> std::io::Result<()> {
    if saved.outputs.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    write_json(path, saved)
}

fn write_json(path: &Path, value: &impl Serialize) -> std::io::Result<()> {
    use std::io::Write as _;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(&serde_json::to_vec(value)?)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)
}

/// Give back the headers a killed process left in manual mode.
fn recover(port: &mut dyn FanController, path: &Path) -> Result<()> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(Error::Other(format!("{}: {e}", path.display()))),
    };
    match serde_json::from_slice::<SavedFile>(&bytes) {
        Ok(saved) if saved.chip == port.chip_name() => {
            for (&channel, state) in &saved.outputs {
                // After a reboot the BIOS has set the header up again, maybe differently.
                if channel < port.channels() && port.read_output(channel)?.manual {
                    port.restore(channel, state)?;
                    tracing::warn!(
                        "motherboard fan {}: BIOS control restored after an unclean exit",
                        channel + 1
                    );
                }
            }
        }
        Ok(saved) => tracing::warn!("ignoring saved fan state of another chip ({})", saved.chip),
        Err(e) => tracing::warn!("ignoring unreadable {}: {e}", path.display()),
    }
    write_saved(path, &SavedFile::default())
        .map_err(|e| Error::Other(format!("{}: {e}", path.display())))
}

fn text_setting(settings: &DeviceSettings, key: &str) -> Option<String> {
    match settings.get(key) {
        Some(SettingValue::Text(t)) if !t.trim().is_empty() => Some(t.trim().to_owned()),
        _ => None,
    }
}

fn bool_setting(key: &str, name: &str, description: &str) -> SettingDescriptor {
    SettingDescriptor {
        key: key.into(),
        name: name.into(),
        description: Some(description.into()),
        kind: SettingKind::Bool,
        default: SettingValue::Bool(false),
    }
}

/// Creates the driver. It has no endpoints, so it never takes part in device scans; the manager
/// opens it by itself.
pub(crate) struct MoboFactory {
    open: OpenController,
    board: BoardInfo,
    saved_path: PathBuf,
}

impl MoboFactory {
    pub fn new(open: OpenController, board: BoardInfo, saved_path: PathBuf) -> Self {
        Self {
            open,
            board,
            saved_path,
        }
    }

    /// Kept next to the saved BIOS state.
    fn calibration_path(&self) -> PathBuf {
        self.saved_path.with_file_name("mobo-fans-calibration.json")
    }

    /// `settings` looks up the persisted settings once the device id is known.
    pub fn open(
        &self,
        settings: impl FnOnce(&DeviceId) -> DeviceSettings,
    ) -> Result<Box<dyn DeviceDriver>> {
        self.open_driver(settings)
            .map(|d| Box::new(d) as Box<dyn DeviceDriver>)
    }

    fn open_driver(
        &self,
        settings: impl FnOnce(&DeviceId) -> DeviceSettings,
    ) -> Result<MoboDriver> {
        let mut port = (self.open)()?;
        recover(port.as_mut(), &self.saved_path)?;
        let chip = port.chip_name().to_owned();
        let id = DeviceId::new(PLUGIN_ID, &chip.to_lowercase().replace('+', "-"));
        let settings = settings(&id);
        let enabled = |key| matches!(settings.get(key), Some(SettingValue::Bool(true)));
        let control = enabled(CONTROL_SETTING);
        port.allow_ec_pause(control && enabled(PAUSE_EC_SETTING));
        let rpms = port.read_rpms()?;
        let calibration = CalibrationFile::load(&self.calibration_path(), &chip);

        let mut descriptors = vec![bool_setting(
            CONTROL_SETTING,
            "Control motherboard fans (experimental)",
            "Off: the BIOS controls the fans. On: headers you give a speed or a curve follow it \
             while ZeroRGB runs; the others stay with the BIOS. Leave a header that powers a pump \
             alone.",
        )];
        if control && port.has_ec_firmware() {
            descriptors.push(bool_setting(
                PAUSE_EC_SETTING,
                "Pause the board's own fan firmware",
                "Some headers of this board are driven by a second chip (Smart Fan). It has to be \
                 paused before they can be controlled. While it is paused, its headers you do \
                 not control run at full speed.",
            ));
        }
        let mut fans = Vec::new();
        for i in (0..port.channels()).filter(|&i| control && port.controllable(i)) {
            let measured = calibration.headers.get(&i);
            let default_name = match port.label(i) {
                Some(label) => format!("Motherboard fan {} ({label})", i + 1),
                None => format!("Motherboard fan {}", i + 1),
            };
            let key = format!("name_{}", channel_id(i));
            fans.push(FanChannelInfo {
                id: channel_id(i),
                name: text_setting(&settings, &key).unwrap_or_else(|| default_name.clone()),
                has_rpm: match measured {
                    Some(m) => m.tach.is_some(),
                    None => rpms.get(i).copied().flatten().is_some_and(|r| r > 0),
                },
                is_pump: port.is_pump(i),
                min_percent: measured.map_or(MIN_PERCENT, |m| m.min_percent.max(MIN_PERCENT)),
                allow_zero: false,
            });
            descriptors.push(SettingDescriptor {
                key,
                name: format!("Name of header {}", i + 1),
                description: None,
                kind: SettingKind::Text { max_len: MAX_NAME },
                default: SettingValue::Text(default_name),
            });
        }
        let info = DeviceInfo {
            id,
            name: format!("Motherboard fans ({chip})"),
            vendor: self.board.vendor.clone(),
            plugin_id: PLUGIN_ID.into(),
            device_type: Some(DeviceType::Motherboard),
            zones: vec![],
            fans,
            sensors: vec![],
            displays: vec![],
            settings: descriptors,
            max_fps: 1,
        };
        Ok(MoboDriver {
            saved: SavedFile {
                chip,
                outputs: BTreeMap::new(),
            },
            states: vec![ChannelState::default(); port.channels()],
            port,
            info,
            saved_path: self.saved_path.clone(),
            calibration_path: self.calibration_path(),
            calibration,
            calibrating: None,
            ended: None,
        })
    }

    /// Everything needed to tell whether a board works, for support. Only reads.
    pub fn report(&self, slots: Result<Vec<zerorgb_transport::SlotReport>>) -> MotherboardFans {
        let mut report = MotherboardFans {
            vendor: self.board.vendor.clone(),
            board: self.board.product.clone(),
            bios_version: self.board.bios_version.clone(),
            ..MotherboardFans::default()
        };
        match slots {
            Ok(slots) => {
                report.slots = slots
                    .into_iter()
                    .map(|s| SuperIoSlot {
                        port: s.port,
                        id: s.id,
                        name: s.name,
                        base: s.base,
                    })
                    .collect();
            }
            Err(e) => report.error = Some(e.to_string()),
        }
        match (self.open)() {
            Ok(port) => {
                self.report_fans(port.as_ref(), &mut report);
            }
            Err(e) => report.error = Some(e.to_string()),
        }
        report.text = report_text(&report);
        report
    }

    fn report_fans(&self, port: &dyn FanController, report: &mut MotherboardFans) {
        let chip = port.chip_name();
        report.verified = VERIFIED_CHIPS.iter().any(|v| {
            v.eq_ignore_ascii_case(chip) || v.trim_end_matches('D').eq_ignore_ascii_case(chip)
        });
        report.chip = Some(chip.to_owned());
        report.second_firmware = port.has_ec_firmware();
        let rpms = port.read_rpms().unwrap_or_default();
        let duties = port.read_duties().unwrap_or_default();
        let mut calibration = CalibrationFile::load(&self.calibration_path(), chip);
        report.fans = (0..port.channels())
            .map(|i| {
                let output = port.read_output(i).ok();
                let measured = calibration.headers.remove(&i);
                MotherboardFan {
                    channel: channel_id(i),
                    label: port.label(i).map(str::to_owned),
                    controllable: port.controllable(i),
                    rpm: rpms.get(i).copied().flatten(),
                    percent: duties.get(i).copied().flatten().map(to_percent),
                    manual: output.map(|o| o.manual),
                    mode: output.map(|o| o.mode),
                    responds: measured.as_ref().map(|m| m.responds),
                    tachometer: measured.as_ref().and_then(|m| m.tach).map(channel_id),
                    min_percent: measured.as_ref().map(|m| m.min_percent),
                    points: measured.map(|m| m.points).unwrap_or_default(),
                }
            })
            .collect();
    }
}

fn to_percent(duty: u8) -> u8 {
    ((u32::from(duty) * 100 + 127) / 255) as u8
}

/// The report as Markdown, for a GitHub issue.
fn report_text(r: &MotherboardFans) -> String {
    use std::fmt::Write as _;
    fn cell<T: ToString>(v: Option<T>) -> String {
        v.map_or_else(|| "-".to_owned(), |v| v.to_string())
    }
    let mut out = String::new();
    let _ = writeln!(
        out,
        "ZeroRGB {} ({})",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS
    );
    let _ = writeln!(out, "Board: {} / {}", r.vendor, r.board);
    let _ = writeln!(out, "BIOS: {}", r.bios_version);
    for s in &r.slots {
        let name = s.name.as_deref().unwrap_or("unknown");
        let base = s
            .base
            .map_or_else(|| "-".to_owned(), |b| format!("{b:#06x}"));
        let _ = writeln!(
            out,
            "Super-IO at {:#04x}: id {:#06x}, {name}, base {base}",
            s.port, s.id
        );
    }
    if let Some(chip) = &r.chip {
        let status = if r.verified {
            "verified"
        } else {
            "not verified"
        };
        let _ = writeln!(out, "Controller: {chip} ({status})");
    }
    if r.second_firmware {
        let _ = writeln!(out, "Second fan firmware: yes");
    }
    if let Some(e) = &r.error {
        let _ = writeln!(out, "Error: {e}");
    }
    if r.fans.is_empty() {
        return out;
    }
    out.push_str(
        "\n| Fan | Label | Control | RPM | % | Mode | Follows | Tach | Min % | Measured |\n",
    );
    out.push_str("|---|---|---|---|---|---|---|---|---|---|\n");
    for f in &r.fans {
        let points: Vec<String> = f
            .points
            .iter()
            .map(|(percent, rpm)| format!("{percent}:{rpm}"))
            .collect();
        let mode = match (f.mode, f.manual) {
            (Some(mode), Some(true)) => format!("{mode:#04x} manual"),
            (Some(mode), _) => format!("{mode:#04x}"),
            _ => "-".to_owned(),
        };
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {mode} | {} | {} | {} | {} |",
            f.channel,
            f.label.as_deref().unwrap_or("-"),
            f.controllable,
            cell(f.rpm),
            cell(f.percent),
            cell(f.responds),
            f.tachometer.as_deref().unwrap_or("-"),
            cell(f.min_percent),
            points.join(" "),
        );
    }
    out
}

impl DriverFactory for MoboFactory {
    fn id(&self) -> &str {
        PLUGIN_ID
    }

    fn matches(&self, _primary: &TransportInfo) -> bool {
        false
    }

    fn plan(&self, _primary: &TransportInfo, _unclaimed: &[TransportInfo]) -> Option<ClaimPlan> {
        None
    }

    fn device_id(&self, _plan: &ClaimPlan) -> DeviceId {
        DeviceId::new(PLUGIN_ID, "fans")
    }

    fn create(
        &self,
        _endpoints: Vec<OpenedEndpoint>,
        settings: &DeviceSettings,
    ) -> Result<Box<dyn DeviceDriver>> {
        self.open(|_| settings.clone())
    }
}

fn channel_id(index: usize) -> String {
    format!("fan{}", index + 1)
}

#[derive(Debug, Clone, Default)]
struct ChannelState {
    /// Duty we last wrote.
    duty: Option<u8>,
    /// The tachometer has shown this fan turning.
    seen_turning: bool,
    still_since: Option<Instant>,
    /// Runs at full speed until released.
    stalled: bool,
    /// Times in a row that our value was gone when we came back.
    overridden: u32,
    /// Duty the policy asked for while a calibration holds the headers.
    wanted: Option<u8>,
}

struct MoboDriver {
    port: Box<dyn FanController>,
    info: DeviceInfo,
    saved_path: PathBuf,
    /// BIOS state of every header we control.
    saved: SavedFile,
    states: Vec<ChannelState>,
    calibration_path: PathBuf,
    calibration: CalibrationFile,
    calibrating: Option<Calibration>,
    /// Result of a calibration, until somebody asked for it.
    ended: Option<FanCalibration>,
}

impl MoboDriver {
    fn index(&self, channel: &str) -> Result<usize> {
        (0..self.states.len())
            .find(|&i| channel_id(i) == channel)
            .ok_or_else(|| Error::NotFound(format!("fan channel {channel}")))
    }

    fn save(&self) -> Result<()> {
        write_saved(&self.saved_path, &self.saved)
            .map_err(|e| Error::Other(format!("{}: {e}", self.saved_path.display())))
    }

    /// Remember the BIOS state; without it on disk the header is not touched.
    fn take_over(&mut self, i: usize) -> Result<()> {
        if self.saved.outputs.contains_key(&i) {
            return Ok(());
        }
        let bios = self.port.save(i)?;
        self.saved.outputs.insert(i, bios);
        if let Err(e) = self.save() {
            self.saved.outputs.remove(&i);
            return Err(e);
        }
        tracing::info!("motherboard fan {}: taking over from the BIOS", i + 1);
        Ok(())
    }

    fn write_duty(&mut self, i: usize, duty: u8) -> Result<()> {
        self.port.set_duty(i, duty)?;
        self.states[i].duty = Some(duty);
        Ok(())
    }

    fn release(&mut self, i: usize) -> Result<()> {
        let Some(bios) = self.saved.outputs.get(&i) else {
            return Ok(());
        };
        self.port.restore(i, bios)?;
        self.saved.outputs.remove(&i);
        self.states[i] = ChannelState::default();
        tracing::info!("motherboard fan {}: back under BIOS control", i + 1);
        self.save()
    }

    /// Tachometer input of a header.
    fn tach(&self, i: usize) -> Option<usize> {
        self.calibration.headers.get(&i).map_or(Some(i), |m| m.tach)
    }

    fn step_calibration(&mut self, rpms: &[Option<u32>], now: Instant) {
        let Some(cal) = &mut self.calibrating else {
            return;
        };
        let result = match cal.step(rpms, now) {
            Action::Hold => Ok(()),
            Action::Set(i, percent) => self
                .take_over(i)
                .and_then(|()| self.write_duty(i, to_duty(percent))),
            Action::Measured(i, result) => self.measured(i, result),
            Action::Finished => {
                self.calibrating = None;
                self.ended = Some(FanCalibration::Finished);
                Ok(())
            }
        };
        if let Err(e) = result {
            self.stop_fan_calibration(&e.to_string());
        }
    }

    fn measured(&mut self, i: usize, result: HeaderResult) -> Result<()> {
        tracing::info!("motherboard fan {}: measured {result:?}", i + 1);
        self.calibration.headers.insert(i, result);
        self.give_back(i)?;
        write_json(&self.calibration_path, &self.calibration)
            .map_err(|e| Error::Other(format!("{}: {e}", self.calibration_path.display())))
    }

    /// Leave a header as its policy wants it after the calibration used it.
    fn give_back(&mut self, i: usize) -> Result<()> {
        match self.states[i].wanted {
            Some(duty) => self.write_duty(i, duty),
            None => self.release(i),
        }
    }

    fn release_with_retries(&mut self, i: usize) {
        for attempt in 1..=RELEASE_ATTEMPTS {
            match self.release(i) {
                Ok(()) => break,
                Err(e) if attempt == RELEASE_ATTEMPTS => tracing::error!(
                    "motherboard fan {}: cannot give control back to the BIOS: {e}",
                    i + 1
                ),
                Err(_) => {}
            }
        }
    }

    fn check_stall(&mut self, i: usize, rpm: Option<u32>, now: Instant) {
        let controlled = self.saved.outputs.contains_key(&i);
        let st = &mut self.states[i];
        let Some(rpm) = rpm else { return };
        if rpm > 0 {
            st.seen_turning = true;
            st.still_since = None;
            return;
        }
        let should_turn = controlled
            && st.seen_turning
            && st.duty.is_some_and(|d| d > to_duty(STALL_MIN_PERCENT));
        if !should_turn {
            st.still_since = None;
            return;
        }
        let since = *st.still_since.get_or_insert(now);
        if !st.stalled && now.saturating_duration_since(since) >= STALL_AFTER {
            st.stalled = true;
            tracing::error!("motherboard fan {} stopped; running it at 100%", i + 1);
            if let Err(e) = self.write_duty(i, 255) {
                // The next `set_fan_percent` writes it again.
                tracing::warn!("motherboard fan {}: {e}", i + 1);
            }
        }
    }
}

impl DeviceDriver for MoboDriver {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn render(&mut self, _frame: &LightingFrame) -> Result<()> {
        Ok(())
    }

    fn set_fan_percent(&mut self, channel: &str, percent: u8) -> Result<()> {
        let i = self.index(channel)?;
        self.states[i].wanted = Some(to_duty(percent));
        if self.calibrating.is_some() {
            return Ok(());
        }
        self.take_over(i)?;
        if let Some(duty) = self.states[i].duty {
            let now = self.port.read_output(i)?;
            let ours = now.manual && now.duty == duty;
            let st = &mut self.states[i];
            st.overridden = if ours { 0 } else { st.overridden + 1 };
        }
        if self.states[i].stalled {
            self.write_duty(i, 255)?;
            return Err(Error::Other("the fan stopped; running it at 100%".into()));
        }
        self.write_duty(i, to_duty(percent))?;
        if self.states[i].overridden >= MAX_OVERRIDDEN {
            return Err(Error::Other(
                "the BIOS or another program keeps changing this fan".into(),
            ));
        }
        Ok(())
    }

    fn release_fan(&mut self, channel: &str) -> Result<()> {
        let i = self.index(channel)?;
        self.states[i].wanted = None;
        // The calibration gives the header it is using back by itself.
        if self.calibrating.as_ref().and_then(Calibration::current) == Some(i) {
            return Ok(());
        }
        self.release(i)
    }

    fn read_fan_rpm(&mut self) -> Result<HashMap<String, u32>> {
        let rpms = self.port.read_rpms()?;
        let now = Instant::now();
        if self.calibrating.is_some() {
            self.step_calibration(&rpms, now);
        } else {
            for i in 0..self.states.len() {
                let rpm = self.tach(i).and_then(|t| rpms.get(t).copied().flatten());
                self.check_stall(i, rpm, now);
            }
        }
        Ok((0..self.states.len())
            .filter_map(|i| Some((channel_id(i), rpms.get(self.tach(i)?).copied().flatten()?)))
            .collect())
    }

    fn start_fan_calibration(&mut self) -> Result<()> {
        if self.calibrating.is_some() {
            return Err(Error::Other("already measuring the fans".into()));
        }
        // A pump must not be slowed down, not even for a few seconds.
        let channels: Vec<usize> = (0..self.states.len())
            .filter(|&i| {
                let id = channel_id(i);
                self.info.fans.iter().any(|f| f.id == id && !f.is_pump)
            })
            .collect();
        if channels.is_empty() {
            return Err(Error::Unsupported("no fan header to measure".into()));
        }
        self.ended = None;
        self.calibrating = Some(Calibration::new(channels));
        Ok(())
    }

    fn stop_fan_calibration(&mut self, reason: &str) {
        let Some(cal) = self.calibrating.take() else {
            return;
        };
        if let Some(i) = cal.current() {
            if let Err(e) = self.give_back(i) {
                tracing::warn!("motherboard fan {}: {e}", i + 1);
                self.release_with_retries(i);
            }
        }
        self.ended = Some(FanCalibration::Aborted(reason.to_owned()));
    }

    fn fan_calibration(&mut self) -> Option<FanCalibration> {
        match &self.calibrating {
            Some(cal) => Some(FanCalibration::Running {
                channel: cal.current().map(channel_id),
                done: cal.done(),
                total: cal.total(),
            }),
            None => self.ended.take(),
        }
    }

    fn shutdown(&mut self) {
        let controlled: Vec<usize> = self.saved.outputs.keys().copied().collect();
        self.calibrating = None;
        for i in controlled {
            self.release_with_retries(i);
        }
    }
}

/// Also covers a worker that panicked and never called `shutdown`.
impl Drop for MoboDriver {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use parking_lot::Mutex;
    use zerorgb_transport::FanOutput;

    pub(crate) const BIOS: FanOutput = FanOutput {
        manual: false,
        mode: 4,
        duty: 90,
    };

    pub(crate) struct FakeChip {
        pub outputs: Vec<FanOutput>,
        pub rpms: Vec<Option<u32>>,
        pub writes: usize,
    }

    #[derive(Clone)]
    pub(crate) struct FakePort(pub Arc<Mutex<FakeChip>>);

    impl FakePort {
        pub fn new() -> Self {
            Self(Arc::new(Mutex::new(FakeChip {
                outputs: vec![BIOS; 2],
                rpms: vec![Some(1000), Some(0)],
                writes: 0,
            })))
        }

        pub fn factory(&self, saved_path: PathBuf) -> MoboFactory {
            let port = self.clone();
            let open: OpenController = Arc::new(move || Ok(Box::new(port.clone())));
            MoboFactory::new(open, BoardInfo::default(), saved_path)
        }
    }

    impl FanController for FakePort {
        fn chip_name(&self) -> &'static str {
            "NCT6798D"
        }
        fn channels(&self) -> usize {
            2
        }
        fn read_rpms(&self) -> Result<Vec<Option<u32>>> {
            Ok(self.0.lock().rpms.clone())
        }
        fn read_output(&self, channel: usize) -> Result<FanOutput> {
            Ok(self.0.lock().outputs[channel])
        }
        fn controllable(&self, _channel: usize) -> bool {
            true
        }
        fn read_duties(&self) -> Result<Vec<Option<u8>>> {
            Ok(self.0.lock().outputs.iter().map(|o| Some(o.duty)).collect())
        }
        fn save(&self, channel: usize) -> Result<Vec<u8>> {
            let out = self.read_output(channel)?;
            Ok(vec![out.mode, out.duty])
        }
        fn set_duty(&mut self, channel: usize, duty: u8) -> Result<()> {
            let mut chip = self.0.lock();
            chip.outputs[channel] = FanOutput {
                manual: true,
                mode: 0,
                duty,
            };
            chip.writes += 1;
            Ok(())
        }
        fn restore(&mut self, channel: usize, saved: &[u8]) -> Result<()> {
            let mut chip = self.0.lock();
            chip.outputs[channel] = FanOutput {
                manual: false,
                mode: saved[0],
                duty: saved[1],
            };
            chip.writes += 1;
            Ok(())
        }
    }

    fn saved_path(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("zerorgb-mobo-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("mobo-fans.json")
    }

    fn open(factory: &MoboFactory, control: bool) -> Box<dyn DeviceDriver> {
        factory
            .open(|_| DeviceSettings::from([("control".into(), SettingValue::Bool(control))]))
            .unwrap()
    }

    fn manual(percent: u8) -> FanOutput {
        FanOutput {
            manual: true,
            mode: 0,
            duty: to_duty(percent),
        }
    }

    #[test]
    fn percent_to_duty() {
        assert_eq!((to_duty(0), to_duty(50), to_duty(100)), (0, 128, 255));
    }

    #[test]
    fn offers_no_fans_until_control_is_enabled() {
        let port = FakePort::new();
        let factory = port.factory(saved_path("off"));
        let off = factory.open(|_| DeviceSettings::new()).unwrap();
        assert_eq!(off.info().fans.len(), 0);
        let fans = open(&factory, true).info().fans.clone();
        assert_eq!(fans.len(), 2);
        assert!(fans[0].has_rpm && !fans[1].has_rpm);
        assert_eq!(port.0.lock().writes, 0);
    }

    #[test]
    fn release_and_drop_restore_the_bios() {
        let port = FakePort::new();
        let path = saved_path("release");
        let mut d = open(&port.factory(path.clone()), true);
        d.set_fan_percent("fan1", 50).unwrap();
        d.set_fan_percent("fan2", 60).unwrap();
        assert_eq!(port.0.lock().outputs, [manual(50), manual(60)]);
        d.release_fan("fan1").unwrap();
        assert_eq!(port.0.lock().outputs, [BIOS, manual(60)]);
        assert!(path.exists());
        drop(d);
        assert_eq!(port.0.lock().outputs, [BIOS, BIOS]);
        assert!(!path.exists());
    }

    #[test]
    fn next_start_recovers_from_a_kill() {
        let port = FakePort::new();
        let path = saved_path("kill");
        let factory = port.factory(path.clone());
        let mut d = open(&factory, true);
        d.set_fan_percent("fan1", 50).unwrap();
        Box::leak(d); // killed: no shutdown, no drop
                      // Recovered even though control was turned off in the meantime.
        let _d = open(&factory, false);
        assert_eq!(port.0.lock().outputs[0], BIOS);
        assert!(!path.exists());
    }

    #[test]
    fn recovery_leaves_a_header_the_bios_took_back() {
        let port = FakePort::new();
        let factory = port.factory(saved_path("reboot"));
        let mut d = open(&factory, true);
        d.set_fan_percent("fan1", 50).unwrap();
        Box::leak(d);
        let after_reboot = FanOutput {
            mode: 1,
            duty: 70,
            ..BIOS
        };
        port.0.lock().outputs[0] = after_reboot;
        let _d = open(&factory, true);
        assert_eq!(port.0.lock().outputs[0], after_reboot);
    }

    #[test]
    fn does_not_write_without_a_restore_file() {
        let port = FakePort::new();
        let path = saved_path("readonly");
        // A directory in place of the temporary file makes saving fail.
        std::fs::create_dir_all(path.with_extension("json.tmp")).unwrap();
        let mut d = open(&port.factory(path), true);
        assert!(d.set_fan_percent("fan1", 50).is_err());
        assert_eq!(port.0.lock().writes, 0);
    }

    #[test]
    fn stalled_fan_runs_at_full_speed_until_released() {
        let port = FakePort::new();
        let mut d = port
            .factory(saved_path("stall"))
            .open_driver(|_| DeviceSettings::from([("control".into(), SettingValue::Bool(true))]))
            .unwrap();
        let t0 = Instant::now();
        d.set_fan_percent("fan1", 50).unwrap();
        d.check_stall(0, Some(900), t0);
        d.check_stall(0, Some(0), t0);
        assert_eq!(port.0.lock().outputs[0], manual(50));
        d.check_stall(0, Some(0), t0 + STALL_AFTER);
        assert_eq!(port.0.lock().outputs[0], manual(100));
        assert!(d.set_fan_percent("fan1", 50).is_err());
        assert_eq!(port.0.lock().outputs[0], manual(100));
        d.release_fan("fan1").unwrap();
        d.set_fan_percent("fan1", 50).unwrap();
        // A header whose tachometer never moved has no fan we could judge.
        d.set_fan_percent("fan2", 50).unwrap();
        d.check_stall(1, Some(0), t0);
        d.check_stall(1, Some(0), t0 + STALL_AFTER * 2);
        assert_eq!(port.0.lock().outputs, [manual(50), manual(50)]);
    }

    #[test]
    fn reports_firmware_that_fights_back() {
        let port = FakePort::new();
        let mut d = open(&port.factory(saved_path("fight")), true);
        d.set_fan_percent("fan1", 50).unwrap();
        for attempt in 1..=MAX_OVERRIDDEN {
            port.0.lock().outputs[0] = BIOS;
            let res = d.set_fan_percent("fan1", 50);
            assert_eq!(res.is_err(), attempt == MAX_OVERRIDDEN);
        }
        d.set_fan_percent("fan1", 50).unwrap();
    }

    #[test]
    fn headers_can_be_named() {
        let port = FakePort::new();
        let d = port
            .factory(saved_path("name"))
            .open(|_| {
                DeviceSettings::from([
                    ("control".into(), SettingValue::Bool(true)),
                    ("name_fan2".into(), SettingValue::Text("Rear".into())),
                ])
            })
            .unwrap();
        let names: Vec<_> = d.info().fans.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Motherboard fan 1", "Rear"]);
    }

    #[test]
    fn stopping_a_calibration_gives_the_headers_back() {
        let port = FakePort::new();
        let mut d = open(&port.factory(saved_path("cal-stop")), true);
        d.set_fan_percent("fan1", 60).unwrap();
        d.start_fan_calibration().unwrap();
        d.read_fan_rpm().unwrap();
        assert_eq!(port.0.lock().outputs, [manual(100), BIOS]);
        // The policy goes on, but does not disturb the measurement.
        d.set_fan_percent("fan1", 40).unwrap();
        assert_eq!(port.0.lock().outputs[0], manual(100));
        d.stop_fan_calibration("too hot");
        assert_eq!(port.0.lock().outputs, [manual(40), BIOS]);
        assert_eq!(
            d.fan_calibration(),
            Some(FanCalibration::Aborted("too hot".into()))
        );
        assert_eq!(d.fan_calibration(), None);
    }

    #[test]
    fn calibration_results_are_used_after_reopening() {
        let port = FakePort::new();
        let factory = port.factory(saved_path("cal-file"));
        let mut d = factory
            .open_driver(|_| DeviceSettings::from([("control".into(), SettingValue::Bool(true))]))
            .unwrap();
        let result = HeaderResult {
            tach: Some(0),
            responds: true,
            min_percent: 35,
            points: vec![(100, 1000), (35, 300)],
        };
        d.measured(1, result).unwrap();
        drop(d);
        let mut d = open(&factory, true);
        let fan = &d.info().fans[1];
        assert!(fan.has_rpm && fan.min_percent == 35);
        assert_eq!(d.read_fan_rpm().unwrap()["fan2"], 1000);
        let report = factory.report(Ok(vec![]));
        assert!(report.verified);
        assert_eq!(report.fans[1].min_percent, Some(35));
        assert!(report.text.contains("100:1000 35:300"), "{}", report.text);
    }
}
