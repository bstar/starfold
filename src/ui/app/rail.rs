//! Kitty reports only whole terminal cells. With top-left placement the
//! remaining client pixels already occupy part of the bottom rail.
use starcore::terminal_graphics::protocol::Viewport;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Rail {
    grid: Option<(u32, u32)>,
    changed: Option<Instant>,
    pending: Option<std::thread::JoinHandle<Option<u16>>>,
    pub inset: u16,
}

impl Rail {
    pub fn poll(&mut self, v: Viewport) -> bool {
        let grid = (v.width, v.height);
        if self.grid != Some(grid) {
            self.grid = Some(grid);
            self.changed = Some(Instant::now());
            self.inset = 0;
        }
        if self.pending.as_ref().is_some_and(|p| p.is_finished()) {
            let result = self.pending.take().unwrap().join().ok().flatten();
            if self.changed.is_none() {
                self.inset = result.unwrap_or(0);
                return self.inset != 0;
            }
        }
        if self.pending.is_none()
            && self
                .changed
                .is_some_and(|t| t.elapsed() >= Duration::from_millis(150))
        {
            self.changed = None;
            if std::env::var_os("WAYLAND_DISPLAY").is_some()
                && std::env::var_os("KITTY_WINDOW_ID").is_some()
            {
                self.pending = std::thread::Builder::new()
                    .spawn(move || {
                        let out = std::process::Command::new("starwm")
                            .args(["status", "--json"])
                            .output()
                            .ok()?;
                        let status: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
                        inset(&status, v)
                    })
                    .ok();
            }
        }
        false
    }
}

fn inset(status: &serde_json::Value, v: Viewport) -> Option<u16> {
    let mut matches = status["windows"].as_array()?.iter().filter_map(|win| {
        if win["app"] != "starfold" || win["visible"] != true {
            return None;
        }
        let dx = win["w"].as_u64()?.checked_sub(v.width.into())?;
        let dy = win["h"].as_u64()?.checked_sub(v.height.into())?;
        (dx < u64::from(v.width / u32::from(v.columns.max(1)))
            && dy < u64::from(v.height / u32::from(v.rows.max(1)))
            && dy <= 20)
            .then_some(dy as u16)
    });
    let first = matches.next()?;
    matches.all(|n| n == first).then_some(first)
}

#[test]
fn count_only_unambiguous_subcell_remainders() {
    let v = Viewport {
        width: 1827,
        height: 2080,
        columns: 261,
        rows: 130,
        ..Default::default()
    };
    let mut status = serde_json::json!({"windows":[
        {"app":"starfold","visible":true,"w":1832,"h":2088},
        {"app":"starfold","visible":true,"w":1832,"h":2096}
    ]});
    assert_eq!(inset(&status, v), Some(8));
    status["windows"][1]["h"] = 2083.into();
    assert_eq!(inset(&status, v), None);
    status["windows"][0]["visible"] = false.into();
    assert_eq!(inset(&status, v), Some(3));
}
