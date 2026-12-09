//! Touch input. Linux only (evdev). The ELECROW 7" reports up to 5 touches; v1 uses one, since
//! multi touch is a non goal (SPEC.md). docs/HARDWARE.md has its measured axis ranges.

use carlink_proto::{Touch, TouchAction};

/// Panel axis ranges as reported by the device (ABS_X / ABS_Y max), not the screen pixels.
#[derive(Debug, Clone, Copy)]
pub struct AxisRange {
    pub max_x: u32,
    pub max_y: u32,
    pub invert_x: bool,
    pub invert_y: bool,
}

impl AxisRange {
    pub fn to_touch(&self, action: TouchAction, x: u32, y: u32) -> Touch {
        let x = if self.invert_x {
            self.max_x.saturating_sub(x)
        } else {
            x
        };
        let y = if self.invert_y {
            self.max_y.saturating_sub(y)
        } else {
            y
        };
        Touch::from_panel(action, x, y, self.max_x, self.max_y)
    }
}

/// Linux input event codes (linux/input-event-codes.h). Kept here as plain numbers so the
/// tracker builds and tests on any OS.
pub const EV_SYN: u16 = 0x00;
pub const EV_KEY: u16 = 0x01;
pub const EV_ABS: u16 = 0x03;
pub const SYN_REPORT: u16 = 0x00;
pub const BTN_TOUCH: u16 = 0x14a;
const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;

/// Turns a single touch evdev stream into dongle `Touch` messages. Events are buffered until
/// SYN_REPORT, which ends one report and is the only event that can produce a message:
/// Down when the finger lands, Move when it moves while down, Up when it lifts. Multi touch
/// events are ignored (SPEC non goal).
#[derive(Debug, Clone)]
pub struct TouchTracker {
    range: AxisRange,
    x: u32,
    y: u32,
    down: bool,
    /// Finger state set by BTN_TOUCH in the current report, if any.
    pending: Option<bool>,
    /// Position last sent, to skip reports that changed nothing.
    sent: Option<(u32, u32)>,
}

impl TouchTracker {
    pub fn new(range: AxisRange) -> Self {
        Self {
            range,
            x: 0,
            y: 0,
            down: false,
            pending: None,
            sent: None,
        }
    }

    pub fn event(&mut self, ty: u16, code: u16, value: i32) -> Option<Touch> {
        let v = u32::try_from(value).unwrap_or(0);
        match (ty, code) {
            (EV_ABS, ABS_X) => self.x = v,
            (EV_ABS, ABS_Y) => self.y = v,
            (EV_KEY, BTN_TOUCH) => self.pending = Some(value != 0),
            (EV_SYN, SYN_REPORT) => return self.report(),
            _ => {}
        }
        None
    }

    fn report(&mut self) -> Option<Touch> {
        let action = match (self.pending.take(), self.down) {
            (Some(true), false) => TouchAction::Down,
            (Some(false), true) => TouchAction::Up,
            (_, true) if self.sent != Some((self.x, self.y)) => TouchAction::Move,
            _ => return None,
        };
        self.down = action != TouchAction::Up;
        self.sent = Some((self.x, self.y));
        Some(self.range.to_touch(action, self.x, self.y))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum InputError {
    #[error("touch device: {0}")]
    Io(#[from] std::io::Error),
    #[error("no touch device found (looked for ABS_X, ABS_Y and BTN_TOUCH in /dev/input)")]
    NoDevice,
    #[error("{0} doesn't report ABS_X and ABS_Y ranges")]
    NoAxes(String),
}

#[cfg(target_os = "linux")]
pub fn list_touch_devices() -> Vec<(std::path::PathBuf, String)> {
    evdev::enumerate()
        .filter(|(_, d)| is_touch_panel(d))
        .map(|(p, d)| (p, d.name().unwrap_or("unnamed").to_owned()))
        .collect()
}

#[cfg(target_os = "linux")]
fn is_touch_panel(d: &evdev::Device) -> bool {
    let axes = d.supported_absolute_axes().is_some_and(|a| {
        a.contains(evdev::AbsoluteAxisCode::ABS_X) && a.contains(evdev::AbsoluteAxisCode::ABS_Y)
    });
    let touch = d
        .supported_keys()
        .is_some_and(|k| k.contains(evdev::KeyCode::BTN_TOUCH));
    axes && touch
}

/// An open touch panel, grabbed so nothing else (the console, a desktop) sees its events.
#[cfg(target_os = "linux")]
pub struct TouchPanel {
    dev: evdev::Device,
    tracker: TouchTracker,
    pub path: std::path::PathBuf,
    pub name: String,
    pub range: AxisRange,
}

#[cfg(target_os = "linux")]
impl TouchPanel {
    /// Open `path`, or the first touch panel found if it's `None`. The axis maximums come from
    /// the device (docs/HARDWARE.md: the ELECROW reports 1024 and 600).
    pub fn open(
        path: Option<&std::path::Path>,
        invert_x: bool,
        invert_y: bool,
    ) -> Result<Self, InputError> {
        let (path, mut dev) = match path {
            Some(p) => (p.to_path_buf(), evdev::Device::open(p)?),
            None => evdev::enumerate()
                .find(|(_, d)| is_touch_panel(d))
                .ok_or(InputError::NoDevice)?,
        };
        let name = dev.name().unwrap_or("unnamed").to_owned();
        let (mut max_x, mut max_y) = (None, None);
        for (axis, info) in dev.get_absinfo()? {
            match axis {
                evdev::AbsoluteAxisCode::ABS_X => max_x = u32::try_from(info.maximum()).ok(),
                evdev::AbsoluteAxisCode::ABS_Y => max_y = u32::try_from(info.maximum()).ok(),
                _ => {}
            }
        }
        let (Some(max_x), Some(max_y)) = (max_x, max_y) else {
            return Err(InputError::NoAxes(name));
        };
        let range = AxisRange {
            max_x,
            max_y,
            invert_x,
            invert_y,
        };
        dev.grab()?;
        Ok(Self {
            dev,
            tracker: TouchTracker::new(range),
            path,
            name,
            range,
        })
    }

    /// Block until the panel sends events, then return the touches they make (often none).
    pub fn read(&mut self) -> Result<Vec<Touch>, InputError> {
        let mut out = Vec::new();
        for ev in self.dev.fetch_events()? {
            if let Some(t) = self.tracker.event(ev.event_type().0, ev.code(), ev.value()) {
                out.push(t);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABS_X: u16 = 0;
    const ABS_Y: u16 = 1;

    fn tracker() -> TouchTracker {
        TouchTracker::new(AxisRange {
            max_x: 1024,
            max_y: 600,
            invert_x: false,
            invert_y: false,
        })
    }

    /// Feed one evdev report (events then SYN_REPORT) and return what came out.
    fn report(t: &mut TouchTracker, events: &[(u16, u16, i32)]) -> Option<Touch> {
        for &(ty, code, value) in events {
            assert_eq!(t.event(ty, code, value), None, "only SYN_REPORT emits");
        }
        t.event(EV_SYN, SYN_REPORT, 0)
    }

    #[test]
    fn a_tap_is_down_then_up_at_the_same_spot() {
        let mut t = tracker();
        let down = report(
            &mut t,
            &[
                (EV_ABS, ABS_X, 512),
                (EV_ABS, ABS_Y, 300),
                (EV_KEY, BTN_TOUCH, 1),
            ],
        );
        assert_eq!(
            down,
            Some(Touch {
                action: TouchAction::Down,
                x: 5000,
                y: 5000
            })
        );
        let up = report(&mut t, &[(EV_KEY, BTN_TOUCH, 0)]);
        assert_eq!(
            up,
            Some(Touch {
                action: TouchAction::Up,
                x: 5000,
                y: 5000
            })
        );
    }

    #[test]
    fn a_drag_sends_moves_between_down_and_up() {
        let mut t = tracker();
        report(
            &mut t,
            &[
                (EV_ABS, ABS_X, 0),
                (EV_ABS, ABS_Y, 0),
                (EV_KEY, BTN_TOUCH, 1),
            ],
        );
        let m = report(&mut t, &[(EV_ABS, ABS_X, 1024)]);
        assert_eq!(
            m,
            Some(Touch {
                action: TouchAction::Move,
                x: 10_000,
                y: 0
            })
        );
        let m = report(&mut t, &[(EV_ABS, ABS_Y, 600)]);
        assert_eq!(
            m,
            Some(Touch {
                action: TouchAction::Move,
                x: 10_000,
                y: 10_000
            })
        );
        let up = report(&mut t, &[(EV_KEY, BTN_TOUCH, 0)]);
        assert_eq!(up.map(|u| u.action), Some(TouchAction::Up));
    }

    #[test]
    fn a_report_with_no_change_sends_nothing() {
        let mut t = tracker();
        report(
            &mut t,
            &[
                (EV_ABS, ABS_X, 10),
                (EV_ABS, ABS_Y, 10),
                (EV_KEY, BTN_TOUCH, 1),
            ],
        );
        assert_eq!(report(&mut t, &[(EV_ABS, ABS_X, 10)]), None);
        assert_eq!(report(&mut t, &[]), None);
    }

    #[test]
    fn movement_without_a_finger_down_is_ignored() {
        let mut t = tracker();
        assert_eq!(
            report(&mut t, &[(EV_ABS, ABS_X, 100), (EV_ABS, ABS_Y, 100)]),
            None
        );
    }

    #[test]
    fn multi_touch_events_are_ignored() {
        let mut t = tracker();
        // ABS_MT_SLOT, ABS_MT_POSITION_X, ABS_MT_TRACKING_ID: single touch only in v1.
        assert_eq!(
            report(
                &mut t,
                &[(EV_ABS, 0x2f, 1), (EV_ABS, 0x35, 900), (EV_ABS, 0x39, 7)]
            ),
            None
        );
    }

    #[test]
    fn inverted_axis_flips() {
        let r = AxisRange {
            max_x: 1024,
            max_y: 600,
            invert_x: true,
            invert_y: false,
        };
        let t = r.to_touch(TouchAction::Down, 0, 600);
        assert_eq!((t.x, t.y), (10_000, 10_000));
    }
}
