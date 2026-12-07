//! The tray flyout: the current device, Windows audio routing and quick connections.
//! The window fits the page and hides on Escape or when it loses focus.
//!
//! Which parts show, the error shown and where a fix leads:
//! `ui_model::view::flyout`, with the tests.

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, AsyncApp, Context, Div, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, WeakEntity, Window, div, px,
};
use ipc::{AudioDevice, ErrorInfo, Method, StreamState};
use ui_model::i18n::{t, tm};
use ui_model::profile::{
    AudioEntry, DeviceFields, audio_entries, entry_of, hifi_cable, is_hifi_cable, is_vb_cable, profiles_of, vb_cable,
};
use ui_model::view::devices::{device_profile_updates, first_device_profile};
use ui_model::view::flyout::{FixTarget, FlyoutError, fix_target, flyout_error, flyout_parts};
use ui_model::view::home::card_press;
use ui_model::view::stream::{entry_state, stream_active, stream_status_text};

use crate::app;
use crate::core::Core;
use crate::screens::home::codec_picker;
use crate::screens::status::capture_sign_to;
use crate::shell;
use crate::theme::{self, ActivePalette as _};
use crate::ui::mixer::MixerList;
use crate::ui::stream::{
    ConnectButton, VolumeControl, adapter_drivers, battery_level, bud_batteries, copy_error, current_profile, dot,
    fix_for, fix_icon, is_app_fault, mic_row, report_error, ring_sized, run_fix, state_colors,
};
use crate::ui::{self, ButtonKind, IconName, icon};
use crate::windows;

/// Makes the flyout's page
pub fn open(window: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| Flyout::new(window, cx)).into()
}

/// In the flyout a fix that needs a screen opens the main window there
/// (it closes the flyout)
fn open_main(route: Option<&str>, cx: &mut App) {
    windows::show_main(route.map(app::parse_route), true, cx);
}

pub struct Flyout {
    core: Entity<Core>,
    connect: Entity<ConnectButton>,
    volume: Entity<VolumeControl>,
    advanced: bool,
    busy: bool,
    output_note: Option<bool>,
    /// While the mixer shows (developer mode's volume mixer, issue #223)
    mixer: Option<Entity<MixerList>>,
    /// A failed Connect / Disconnect
    req_error: Option<ErrorInfo>,
    /// What clears it: the stream's state moving on, an adapter's driver
    /// changing (as on Home)
    seen: Option<(StreamState, String)>,
}

impl Flyout {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Flyout {
        let core = app::core(cx);
        cx.observe(&core, |this: &mut Self, core, cx| {
            let now = core.read(cx).snap().map(|s| (s.stream.state, adapter_drivers(s)));
            if this.seen != now {
                // As on Home: until the state moves on or an adapter's driver changes
                if this.seen.is_some() {
                    this.req_error = None;
                }
                this.seen = now;
            }
            cx.notify();
        })
        .detach();
        cx.observe(&app::state(cx), |_, _, cx| cx.notify()).detach();
        let me = cx.weak_entity();
        let connect = cx.new(|cx| {
            ConnectButton::new(true, window, cx).on_error(move |e, cx| {
                let _ = me.update(cx, |this, cx| {
                    this.req_error = Some(e);
                    cx.notify();
                });
            })
        });
        let volume = cx.new(|cx| VolumeControl::new(false, window, cx));
        let seen = core.read(cx).snap().map(|s| (s.stream.state, adapter_drivers(s)));
        Flyout {
            core,
            connect,
            volume,
            advanced: false,
            busy: false,
            output_note: None,
            mixer: None,
            req_error: None,
            seen,
        }
    }

    /// As on Home (issue #86): no device yet, the way to add one
    fn no_device(&self, cx: &App) -> Div {
        let p = cx.palette();
        ui::card(cx)
            .items_center()
            .gap(theme::S3)
            .py(theme::S8)
            .px(theme::S4)
            .text_color(p.text_2)
            .text_center()
            .child(icon(IconName::Headphones).size(px(40.)))
            .child(div().child(t("ui.home.no_device")))
            .child(
                ui::button("fly-add-device", t("ui.home.add_device"), ButtonKind::Strong)
                    .icon(icon(IconName::Add))
                    .on_click(|_, _, cx| open_main(Some("devices"), cx)),
            )
    }

    fn head(&self, entry: Option<&AudioEntry>, cx: &App) -> Option<Div> {
        let p = *cx.palette();
        let snap = self.core.read(cx).snap()?;
        let s = &snap.stream;
        let broadcast = s.broadcast.as_ref().filter(|_| stream_active(s.state));
        let (mark, color) = state_colors(s.state, &p);
        let name = match (broadcast, entry) {
            (Some(name), _) => format!("{} · {name}", t("ui.dev.auracast")),
            (_, Some(e)) => ui_model::view::stream::entry_name(e).to_owned(),
            _ => t("profile.none_selected"),
        };
        let advertised = entry.filter(|_| broadcast.is_none()).map_or("", |e| e.device.name.as_str());
        let individual = entry
            .filter(|e| broadcast.is_none() && stream_active(entry_state(snap, e)))
            .and_then(|e| bud_batteries(&format!("fly-{}", e.key), s, cx));
        let show_total = individual.is_none() && broadcast.is_none() && flyout_parts(snap).battery;
        Some(
            div()
                .flex()
                .flex_col()
                .gap(theme::S1)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(theme::S2)
                        .child(ring_sized(
                            "fly-device-photo",
                            s.state,
                            s.volume,
                            46.,
                            true,
                            ui::product_photo::thumbnail(
                                advertised,
                                if broadcast.is_some() { IconName::Pulse } else { IconName::Headphones },
                                36.,
                            ),
                            cx,
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(name))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(theme::S1)
                                        .text_size(theme::FS_SMALL)
                                        .text_color(color)
                                        .when(s.state != StreamState::Error, |d| d.child(dot(mark)))
                                        .child(div().truncate().child(stream_status_text(s)))
                                        .when(show_total, |d| {
                                            d.child(battery_level("fly-battery", s.battery, false, cx))
                                        }),
                                ),
                        )
                        .children(
                            entry.filter(|_| broadcast.is_none()).map(|e| div().w(px(94.)).child(codec_picker(e, cx))),
                        ),
                )
                .children(individual),
        )
    }

    fn press_device(&mut self, entry: &AudioEntry, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(snap) = self.core.read(cx).snap() else { return };
        let task = super::home::connect_entry(card_press(snap, entry), entry, cx);
        self.busy = true;
        cx.notify();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.req_error = result.err();
                cx.notify();
            });
        })
        .detach();
    }

    fn other_devices(
        &self,
        entries: &[AudioEntry],
        selected: Option<&AudioEntry>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = *cx.palette();
        let others: Vec<_> = entries
            .iter()
            .filter(|e| selected.is_none_or(|s| s.key != e.key))
            .map(|e| {
                let entry = e.clone();
                let name = ui_model::view::stream::entry_name(e);
                div()
                    .flex()
                    .items_center()
                    .gap(theme::S2)
                    .px(theme::S2)
                    .py(theme::S1)
                    .rounded(theme::RADIUS)
                    .bg(p.surface)
                    .child(ui::product_photo::thumbnail(&e.device.name, IconName::Headphones, 26.))
                    .child(div().flex_1().min_w_0().truncate().text_size(theme::FS_SMALL).child(name.to_owned()))
                    .child(
                        ui::icon_button(
                            gpui_kit::SharedString::from(format!("fly-device-connect-{}", e.key)),
                            IconName::Power,
                            format!("{} · {name}", t("connection.connect")),
                        )
                        .xsmall()
                        .h(px(24.))
                        .disabled(self.busy)
                        .on_click(cx.listener(move |this, _, _, cx| this.press_device(&entry, cx))),
                    )
            })
            .collect();
        (!others.is_empty()).then(|| {
            div()
                .id("fly-other-devices")
                .flex()
                .flex_col()
                .gap(theme::S1)
                .max_h(px(108.))
                .overflow_y_scrollbar()
                .children(others)
                .into_any_element()
        })
    }

    fn use_windows_output(&mut self, entry: &AudioEntry, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(snap) = self.core.read(cx).snap().cloned() else { return };
        let entry = entry.clone();
        let outputs = app::request::<Vec<AudioDevice>>(Method::AudioDevices, cx);
        self.busy = true;
        self.output_note = None;
        cx.notify();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result: Result<bool, ErrorInfo> = async {
                let outputs = outputs.await?;
                let profiles = profiles_of(&snap.profiles, &entry.address);
                let existing_id = entry.profile.as_ref().map(|p| p.audio_device_id.as_str());
                let Some(cable) = outputs
                    .iter()
                    .find(|d| Some(d.id.as_str()) == existing_id && (is_vb_cable(d) || is_hifi_cable(d)))
                    .or_else(|| vb_cable(&outputs))
                    .or_else(|| hifi_cable(&outputs))
                else {
                    return Ok(false);
                };
                let fields = DeviceFields {
                    capture_mode: "virtual".into(),
                    audio_device_id: cable.id.clone(),
                    audio_device_name: cable.name.clone(),
                    auto_switch_device: true,
                    ..DeviceFields::default()
                };
                let updates = if profiles.is_empty() {
                    vec![(first_device_profile(&entry.device, &fields, &snap.profiles), None)]
                } else {
                    device_profile_updates(&profiles, &fields).into_iter().map(|(p, name)| (p, Some(name))).collect()
                };
                let was_changed = !updates.is_empty();
                for (profile, original_name) in updates {
                    cx.update(|cx| {
                        app::request::<serde_json::Value>(
                            Method::ProfileSave { profile: Box::new(profile), original_name },
                            cx,
                        )
                    })
                    .await?;
                }
                // If the profile already had the setting but Windows was switched away,
                // replay the active profile so the core can claim and restore the cable.
                if !was_changed
                    && !cable.is_default
                    && stream_active(snap.stream.state)
                    && let Some(profile) =
                        snap.stream.profile.as_ref().filter(|n| profiles.iter().any(|p| p.name == **n))
                {
                    cx.update(|cx| {
                        app::request::<serde_json::Value>(Method::StreamStart { profile: profile.clone() }, cx)
                    })
                    .await?;
                }
                Ok(true)
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                this.output_note = match result {
                    Ok(true) => Some(true),
                    Ok(false) => Some(false),
                    Err(error) => {
                        this.req_error = Some(error);
                        None
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// The crossfeed of the device in use on or off (developer mode; no
    /// Auracast broadcast)
    fn crossfeed(&self, cx: &App) -> Option<AnyElement> {
        let snap = self.core.read(cx).snap()?;
        if snap.stream.broadcast.is_some() && stream_active(snap.stream.state) {
            return None;
        }
        let entries = audio_entries(snap);
        let entry = entry_of(&entries, current_profile(snap))?;
        crate::ui::crossfeed::flyout_switch(entry, cx)
    }

    fn actions(&self, entry: Option<&AudioEntry>, cx: &mut Context<Self>) -> Div {
        let p = *cx.palette();
        let open = ui::icon_button("fly-open", IconName::Open, t("ui.flyout.open_app"))
            .xsmall()
            .w(px(28.))
            .h(px(28.))
            .on_click(|_, _, cx| open_main(None, cx));
        let extra = ui::icon_button("fly-extra", IconName::Settings, t("ui.settings.advanced"))
            .xsmall()
            .w(px(28.))
            .h(px(28.))
            .on_click(cx.listener(|this, _, _, cx| {
                this.advanced = !this.advanced;
                cx.notify();
            }));
        let bar = div().flex().items_center().gap(theme::S1).child(open).child(extra);
        let Some(entry) = entry else {
            return bar.child(div().flex_1().child(self.connect.clone()));
        };
        let state = self.core.read(cx).snap().map_or(StreamState::Idle, |s| entry_state(s, entry));
        let target = entry.clone();
        let connect = entry.clone();
        bar.child(
            div().flex_1().min_w_0().child(
                ui::button("fly-windows-output", t("ui.flyout.windows_output"), ButtonKind::Default)
                    .icon(icon(IconName::Speaker2))
                    .tooltip(t("capture.auto_switch"))
                    .w_full()
                    .h(px(28.))
                    .text_size(theme::FS_SMALL)
                    .disabled(self.busy)
                    .on_click(cx.listener(move |this, _, _, cx| this.use_windows_output(&target, cx))),
            ),
        )
        .child(
            ui::icon_button(
                "fly-connect",
                if stream_active(state) { IconName::PlugDisconnected } else { IconName::Power },
                ui_model::view::stream::connect_label(state),
            )
            .w(px(30.))
            .h(px(28.))
            .text_color(p.accent_fill)
            .disabled(self.busy)
            .on_click(cx.listener(move |this, _, _, cx| this.press_device(&connect, cx))),
        )
    }

    /// The message has the width to itself, the buttons go below it
    fn error(&self, e: FlyoutError, cx: &App) -> Div {
        let p = cx.palette();
        let code = e.code.clone();
        let fix = fix_for(code.as_deref(), &e.message.key, cx);
        let (copy_msg, copy_code) = (e.message.clone(), code.clone());
        let (report_msg, report_code) = (e.message.clone(), code.clone());
        let actions = div()
            .flex()
            .items_center()
            .gap(theme::S1)
            // The fix first, copy and report at the end
            .when_some(fix, |d, f| {
                let target = fix_target(code.as_deref(), &e.message.key, &f);
                d.child(div().min_w_0().child(
                    ui::button("fly-fix", f.label(), ButtonKind::Subtle).icon(icon(fix_icon(&f))).on_click(
                        move |_, window, cx| match target {
                            // Fixes that are a screen of the main window go there
                            FixTarget::Main(route) => open_main(Some(route), cx),
                            // A failure shows as a notice
                            FixTarget::Here => run_fix(&f, window, cx).detach(),
                        },
                    ),
                ))
            })
            .child(div().flex_1())
            .child(
                ui::icon_button("fly-copy", IconName::Copy, t("ui.error.copy_hint"))
                    .on_click(move |_, _, cx| copy_error(&copy_msg, copy_code.as_deref(), cx)),
            )
            .when(is_app_fault(&e.message.key, code.as_deref()), |d| {
                d.child(
                    ui::icon_button("fly-report", IconName::Open, t("ui.error.report_hint"))
                        .on_click(move |_, _, cx| report_error(&report_msg, report_code.as_deref(), cx)),
                )
            });
        div()
            .flex()
            .flex_col()
            .gap(theme::S2)
            .p(theme::S2)
            .border_1()
            .border_color(p.bad_line)
            .rounded(theme::RADIUS)
            .text_size(theme::FS_SMALL)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(theme::S2)
                    .child(div().flex_none().mt(px(1.)).text_color(p.bad_text).child(icon(IconName::ErrorCircle)))
                    .child(div().flex_1().min_w_0().child(tm(Some(&e.message)))),
            )
            .child(actions)
    }

    /// Only when there is something to show: an update, or "Open
    /// BlueCaster" with no Connect beside it
    fn footer(update: bool, open: bool) -> Div {
        div()
            .flex()
            .items_center()
            .justify_end()
            .when(update, |d| {
                d.child(
                    ui::button("fly-update", t("update.available_title"), ButtonKind::Subtle)
                        .icon(icon(IconName::ArrowSync))
                        .on_click(|_, _, cx| open_main(Some("settings"), cx)),
                )
                .child(div().flex_1())
            })
            .when(open, |d| {
                d.child(
                    ui::button("fly-open-app", t("ui.flyout.open_app"), ButtonKind::Default)
                        .icon(icon(IconName::Open))
                        .on_click(|_, _, cx| open_main(None, cx)),
                )
            })
    }
}

impl Render for Flyout {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.palette();
        let page = div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme::S2)
            .p(theme::S2)
            .border_1()
            .border_color(p.border)
            .rounded(theme::RADIUS_CARD)
            .bg(p.bg)
            .overflow_hidden();
        let seen = {
            let core = self.core.read(cx);
            core.snap().filter(|_| core.ready()).map(|snap| {
                (
                    flyout_parts(snap),
                    app::mixer_shown(Some(&snap.settings)),
                    flyout_error(self.req_error.as_ref(), snap),
                    audio_entries(snap),
                    current_profile(snap).cloned(),
                    snap.stream.broadcast.is_some() && stream_active(snap.stream.state),
                )
            })
        };
        // The connection screen while the core is not ready (Gate compact)
        let Some((parts, mixer_shown, error, entries, profile, broadcast)) = seen else {
            self.mixer = None;
            let core = self.core.read(cx);
            return page.min_h(px(200.)).child(shell::connection_screen(&core.conn, true, cx)).into_any_element();
        };

        if !mixer_shown || !self.advanced {
            self.mixer = None;
        } else if self.mixer.is_none() {
            self.mixer = Some(cx.new(|cx| MixerList::new(window, cx)));
        }

        let entry = (!broadcast).then(|| entry_of(&entries, profile.as_ref()).or_else(|| entries.first())).flatten();
        let body: Vec<AnyElement> = if parts.no_device && !broadcast {
            vec![self.no_device(cx).into_any_element()]
        } else {
            let mut body: Vec<AnyElement> =
                self.head(entry, cx).into_iter().map(IntoElement::into_any_element).collect();
            if parts.volume {
                body.push(self.volume.clone().into_any_element());
            }
            body.push(self.actions(entry, cx).into_any_element());
            if self.advanced {
                if entry.is_some() && parts.profile {
                    body.push(ui::device_switcher::device_switcher(cx).into_any_element());
                }
                body.extend(self.crossfeed(cx));
                body.extend(entry.and_then(|e| mic_row(e, cx)));
            }
            body.extend(self.other_devices(&entries, entry, cx));
            body
        };

        page.children(body)
            .when_some(self.output_note, |d, applied| {
                if applied {
                    d.child(ui::hint(t("capture.auto_switch"), cx))
                } else {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(theme::S1)
                            .child(ui::hint(format!("VB-CABLE / Hi-Fi Cable · {}", t("cables.not_installed")), cx))
                            .child(
                                ui::button("fly-cables", t("cables.learn_more"), ButtonKind::Subtle)
                                    .small()
                                    .on_click(|_, _, cx| open_main(Some("devices"), cx)),
                            ),
                    )
                }
            })
            // One click from the taskbar (issue #223)
            .when_some(self.mixer.clone(), |d, mixer| {
                d.child(div().id("fly-mixer").max_h(px(176.)).overflow_y_scrollbar().child(mixer))
            })
            // Kept simple: the capture source is chosen in the main window (issue #86)
            .when(parts.capture, |d| {
                d.child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .gap(theme::S2)
                        .min_w_0()
                        .text_size(theme::FS_SMALL)
                        .child(capture_sign_to(false, |cx| open_main(Some("diagnostics"), cx), cx)),
                )
            })
            .when_some(error, |d, e| d.child(self.error(e, cx)))
            .when(parts.update || (parts.no_device && !broadcast), |d| {
                d.child(Self::footer(parts.update, parts.no_device && !broadcast))
            })
            .child(shell::notice_line(cx))
            .into_any_element()
    }
}
