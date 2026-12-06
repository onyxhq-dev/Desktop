use super::*;
use serde_json::Value;

const POLL: Duration = Duration::from_millis(33);
const STICK: f32 = 96.0;
const BUTTONS: [(&str, &str); 19] = [
    ("cross", "Cross"),
    ("circle", "Circle"),
    ("square", "Square"),
    ("triangle", "Triangle"),
    ("l1", "L1"),
    ("r1", "R1"),
    ("l2", "L2"),
    ("r2", "R2"),
    ("l3", "L3"),
    ("r3", "R3"),
    ("create", "Create"),
    ("options", "Options"),
    ("ps", "PS"),
    ("touchpad", "Touchpad"),
    ("mute", "Mute"),
    ("l4", "L4"),
    ("r4", "R4"),
    ("l5", "L5"),
    ("r5", "R5"),
];

#[derive(Default)]
pub(super) struct LiveController {
    reading: Option<String>,
    latest: Option<Value>,
    failed: Option<String>,
    watching: bool,
}

fn connection_of(state: &Value) -> Option<&'static str> {
    match state.get("transport").and_then(Value::as_str) {
        Some("USB") => Some("Wired"),
        Some("Bluetooth") => Some("Wireless"),
        _ => None,
    }
}

impl AppView {
    fn refresh_if_moved(&mut self, key: &str, state: &Value, cx: &mut Context<Self>) {
        let Some(r) = self.devices.tiles.iter().find(|t| t.key == key).and_then(|t| match &t.status {
            TileStatus::Connected(r) => Some(r),
            _ => None,
        }) else {
            return;
        };
        let charging = matches!(state.get("battery").and_then(|b| b.get("state")).and_then(Value::as_str), Some("charging" | "full"));
        let moved = connection_of(state).is_some_and(|now| r.connection.as_deref() != Some(now));
        if (moved || charging != r.charging) && self.devices.writing.is_none() {
            self.read_back(key, Vec::new(), cx);
        }
    }

    fn watch_controllers(&mut self, cx: &mut Context<Self>) {
        if self.controller.watching {
            return;
        }
        self.controller.watching = true;
        let service = self.hid_service();
        cx.spawn(async move |view, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let Ok(keys) = view.update(cx, |v: &mut Self, _| {
                v.devices
                    .tiles
                    .iter()
                    .filter(|t| matches!(&t.status, TileStatus::Connected(r) if r.tabs.controller))
                    .filter(|t| v.controller.reading.as_deref() != Some(t.key.as_str()))
                    .map(|t| t.key.clone())
                    .collect::<Vec<_>>()
            }) else {
                return;
            };
            for key in keys {
                if let Ok(Ok(state)) = service.controller_input(&key).await {
                    let _ = view.update(cx, |v: &mut Self, cx| v.refresh_if_moved(&key, &state, cx));
                }
            }
        })
        .detach();
    }

    fn controller_wanted(&self) -> Option<String> {
        if self.page != Page::Overview || self.devices.writing.is_some() {
            return None;
        }
        let open = self.devices.open.clone()?;
        let tile = self.devices.tiles.get(self.devices.selected).filter(|t| t.key == open)?;
        let TileStatus::Connected(r) = &tile.status else { return None };
        (r.tabs.controller && crate::activity::ACTIVITY.is_active()).then(|| tile.key.clone())
    }

    pub(super) fn ensure_controller(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.watch_controllers(cx);
        let Some(key) = self.controller_wanted() else { return };
        if self.controller.reading.is_some() {
            return;
        }
        self.controller.reading = Some(key.clone());
        self.controller.failed = None;
        let service = self.hid_service();
        cx.spawn(async move |view, cx| loop {
            if !matches!(view.update(cx, |v: &mut Self, _| v.controller_wanted().as_ref() == Some(&key)), Ok(true)) {
                let _ = view.update(cx, |v: &mut Self, _| v.controller.reading = None);
                return;
            }
            let read = service.controller_input(&key).await;
            let go_on = view.update(cx, |v: &mut Self, cx| {
                match read {
                    Ok(Ok(state)) => {
                        v.controller.failed = None;
                        v.refresh_if_moved(&key, &state, cx);
                        v.controller.latest = Some(state);
                    }
                    Ok(Err(error)) => v.controller.failed = Some(crate::write_safety::problem(&error)),
                    Err(_) => return false,
                }
                cx.notify();
                true
            });
            if !matches!(go_on, Ok(true)) {
                return;
            }
            let slow = view.update(cx, |v: &mut Self, _| v.controller.failed.is_some() || v.devices.tab != DeviceTab::Advanced);
            let wait = if matches!(slow, Ok(true)) { Duration::from_secs(1) } else { POLL };
            cx.background_executor().timer(wait).await;
        })
        .detach();
    }

    pub(super) fn render_controller_live(&self, cx: &mut Context<Self>) -> AnyElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let accent = cx.theme().primary;
        let on_accent = cx.theme().primary_foreground;
        let border = cx.theme().border;
        let mut card = super::widgets::panel(cx)
            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(fg).child("Live input"));
        if let Some(error) = &self.controller.failed {
            card = card.child(div().text_sm().text_color(cx.theme().danger).child(error.clone()));
        }
        let Some(s) = self.controller.latest.as_ref().filter(|s| !s.is_null()) else {
            return card.child(div().text_sm().text_color(muted).child("Waiting for the controller…")).into_any_element();
        };
        let num = |path: &[&str]| path.iter().try_fold(s, |v, k| v.get(*k)).and_then(Value::as_f64).unwrap_or(0.0) as f32;

        let stick = |label: &'static str, x: f32, y: f32| {
            let dot = 10.0;
            let left = (x + 128.0) / 255.0 * (STICK - dot);
            let top = (y + 128.0) / 255.0 * (STICK - dot);
            div().flex().flex_col()
                .gap_1()
                .items_center()
                .child(
                    div()
                        .relative()
                        .size(px(STICK))
                        .rounded_md()
                        .border_1()
                        .border_color(border)
                        .child(div().absolute().left(px(left)).top(px(top)).size(px(dot)).rounded_full().bg(accent)),
                )
                .child(div().text_xs().text_color(muted).child(format!("{label}  {x:.0}, {y:.0}")))
        };
        let trigger = |label: &'static str, value: f32| {
            div().flex().flex_col()
                .gap_1()
                .w(px(140.))
                .child(div().text_xs().text_color(muted).child(format!("{label}  {value:.0}")))
                .child(
                    div()
                        .h(px(8.))
                        .w_full()
                        .rounded_md()
                        .border_1()
                        .border_color(border)
                        .child(div().h_full().w(px(138.0 * value / 255.0)).rounded_md().bg(accent)),
                )
        };

        let buttons = s.get("buttons");
        let chips = BUTTONS.iter().filter_map(|(id, label)| {
            let pressed = buttons?.get(*id)?.as_bool()?;
            Some(
                div()
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .border_1()
                    .border_color(if pressed { accent } else { border })
                    .when(pressed, |d| d.bg(accent))
                    .text_xs()
                    .text_color(if pressed { on_accent } else { muted })
                    .child(*label),
            )
        });
        let text = |line: String| div().text_xs().text_color(muted).child(line);
        let triple = |name: &str| format!("{name}  {:.0} / {:.0} / {:.0}", num(&[name, "x"]), num(&[name, "y"]), num(&[name, "z"]));
        let touch = (0..2)
            .filter_map(|i| {
                let t = s.get("touch")?.get(i)?;
                t.get("active")?.as_bool()?.then(|| format!("#{} {:.0},{:.0}", i + 1, t.get("x").and_then(Value::as_f64).unwrap_or(0.0), t.get("y").and_then(Value::as_f64).unwrap_or(0.0)))
            })
            .collect::<Vec<_>>();
        let battery_state = s.get("battery").and_then(|b| b.get("state")).and_then(Value::as_str).unwrap_or("unknown").to_string();
        let dpad = s.get("dpad").and_then(Value::as_str).unwrap_or("-").to_string();

        card.child(
            h_flex()
                .gap_6()
                .items_start()
                .child(stick("Left stick", num(&["leftStickX"]), num(&["leftStickY"])))
                .child(stick("Right stick", num(&["rightStickX"]), num(&["rightStickY"])))
                .child(
                    div().flex().flex_col()
                        .gap_2()
                        .child(trigger("L2", num(&["leftTrigger"])))
                        .child(trigger("R2", num(&["rightTrigger"])))
                        .child(text(format!("D-pad  {dpad}")))
                        .child(text(format!("Battery  {:.0}% ({battery_state})", num(&["battery", "level"])))),
                ),
        )
        .child(h_flex().flex_wrap().gap_1().children(chips))
        .child(text(triple("gyro")))
        .child(text(triple("accel")))
        .child(text(format!("Touch  {}", if touch.is_empty() { "-".to_string() } else { touch.join("  ") })))
        .into_any_element()
    }
}
