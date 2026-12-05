//! The Linux tray: a StatusNotifierItem (KDE Plasma; GNOME with AppIndicator) for
//! Desktop's status, browsers, diagnostics, events, and settings, and desktop
//! notifications, which work without a tray host. Runs on the main thread, blocked
//! on the session bus (no timers or polling); Hub changes are pushed out as
//! signals. Sandboxed Flatpak apps reach only the names their manifest grants.

mod alerts;
mod dbus;
mod portal;
mod render;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use alerts::Alerts;
use dbus::{Bus, Kind, Message, Value};
use portal::{Outcome, Portal};

use super::launcher;

use crate::app::hub::{Hub, HubEvent};
use crate::platform::TrayExit as Exit;
use crate::platform::tray_menu::{self as menu, Action};

const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const ITEM_INTERFACE: &str = "org.kde.StatusNotifierItem";
const MENU_INTERFACE: &str = "com.canonical.dbusmenu";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const INTROSPECTABLE: &str = "org.freedesktop.DBus.Introspectable";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const BUS: &str = "org.freedesktop.DBus";
const UNKNOWN_METHOD: &str = "org.freedesktop.DBus.Error.UnknownMethod";
const INVALID_ARGS: &str = "org.freedesktop.DBus.Error.InvalidArgs";

/// Generated from `assets/brand/parousia-rounded.webp` with
/// `magick parousia-rounded.webp -filter Lanczos -resize NxN -depth 8 RGBA:tray-N.rgba`;
/// reordered to the ARGB SNI wants at startup. Raw pixels, so the binary
/// carries no image decoder.
const ICONS: [(i32, &[u8]); 2] = [
    (32, include_bytes!("../../../../assets/tray-32.rgba")),
    (48, include_bytes!("../../../../assets/tray-48.rgba")),
];

struct Tray {
    bus: Bus,
    hub: Arc<Hub>,
    name: String,
    revision: AtomicU32,
    pixmaps: Value,
    /// The menu as last sent, to answer `AboutToShow` honestly.
    shown: Mutex<Option<menu::Item>>,
    tooltip: Mutex<String>,
    /// Notifications with an Allow button.
    alerts: Mutex<Alerts>,
    /// The request to the Background portal, in a Flatpak, for Start at login.
    portal: Mutex<Portal>,
}

pub fn run(hub: Arc<Hub>) -> Exit {
    let (bus, mut reader) = match Bus::connect_session() {
        Ok(connection) => connection,
        Err(err) => return Exit::Unavailable(format!("no session bus: {err}")),
    };
    let tray = Arc::new(Tray {
        bus,
        hub: Arc::clone(&hub),
        name: format!("org.kde.StatusNotifierItem-{}-1", std::process::id()),
        revision: AtomicU32::new(1),
        pixmaps: pixmaps(),
        shown: Mutex::new(None),
        tooltip: Mutex::new(String::new()),
        alerts: Mutex::new(Alerts::default()),
        portal: Mutex::new(Portal::default()),
    });

    // Hello has to be first; the rest can be pipelined behind it.
    let setup = [
        Message::method_call(BUS, "/org/freedesktop/DBus", BUS, "Hello", vec![]),
        Message::method_call(
            BUS,
            "/org/freedesktop/DBus",
            BUS,
            "RequestName",
            vec![Value::str(&tray.name), Value::U32(4)],
        ),
        Message::method_call(
            BUS,
            "/org/freedesktop/DBus",
            BUS,
            "AddMatch",
            vec![Value::Str(format!(
                "type='signal',sender='{BUS}',interface='{BUS}',member='NameOwnerChanged',arg0='{WATCHER}'"
            ))],
        ),
        // Presses of a notification's Allow button, and its closing.
        Message::method_call(
            BUS,
            "/org/freedesktop/DBus",
            BUS,
            "AddMatch",
            vec![Value::Str(format!(
                "type='signal',sender='{0}',interface='{0}'",
                alerts::SERVER
            ))],
        ),
        // The Background portal's answer to Start at login, in a Flatpak.
        Message::method_call(
            BUS,
            "/org/freedesktop/DBus",
            BUS,
            "AddMatch",
            vec![Value::Str(format!(
                "type='signal',interface='{}',member='Response'",
                portal::REQUEST
            ))],
        ),
    ];
    for message in &setup {
        if let Err(err) = tray.bus.send(message) {
            return Exit::Unavailable(format!("session bus setup failed: {err}"));
        }
    }
    let mut register_serial = tray.register();

    let listener = Arc::clone(&tray);
    hub.set_listener(Box::new(move |event| listener.on_hub_event(event)));

    loop {
        let message = match dbus::read_message(&mut reader) {
            Ok(message) => message,
            Err(err) => return Exit::Unavailable(format!("lost the session bus: {err}")),
        };
        if matches!(message.kind, Kind::MethodReturn | Kind::Error) {
            tray.alerts
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .answered(&message);
            tray.autostart_answered(&message);
        }
        match message.kind {
            Kind::MethodCall => {
                if let Some(Action::Quit) = tray.handle_call(&message) {
                    return Exit::Quit;
                }
            }
            Kind::Signal if is_watcher_restart(&message) => register_serial = tray.register(),
            Kind::Signal => tray.on_signal(&message),
            Kind::Error
                if message.reply_serial.is_some()
                    && message.reply_serial == register_serial
                    && hub.debug() =>
            {
                println!("Parousia Desktop: no system tray yet. The icon appears when one starts.");
            }
            _ => {}
        }
    }
}

/// Notification bodies and SNI tooltips are markup: hosts render tags in
/// them (KDE turns `<img src>` into a fetch and `<a href>` into a link). The
/// status line holds an Activity's name, which a page can pick, so it gets no
/// tags. Brackets become look-alikes rather than entities, which hosts that
/// take the text as plain would show as `&lt;`.
fn no_markup(text: &str) -> String {
    text.replace('<', "‹").replace('>', "›")
}

fn replace_if_changed(kept: &Mutex<String>, next: String) -> bool {
    let mut kept = kept.lock().unwrap_or_else(|p| p.into_inner());
    if *kept == next {
        return false;
    }
    *kept = next;
    true
}

/// A tray host (re)started and needs to hear about us.
fn is_watcher_restart(message: &Message) -> bool {
    message.sender.as_deref() == Some(BUS)
        && message.member.as_deref() == Some("NameOwnerChanged")
        && message.body.first().and_then(Value::as_str) == Some(WATCHER)
        && message
            .body
            .get(2)
            .and_then(Value::as_str)
            .is_some_and(|owner| !owner.is_empty())
}

/// SNI pixmaps are ARGB32 in network byte order.
fn pixmaps() -> Value {
    Value::Array(
        "(iiay)".into(),
        ICONS
            .iter()
            .map(|(size, rgba)| {
                let argb = rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|[r, g, b, a]| [*a, *r, *g, *b])
                    .collect();
                Value::Struct(vec![
                    Value::I32(*size),
                    Value::I32(*size),
                    Value::Bytes(argb),
                ])
            })
            .collect(),
    )
}

impl Tray {
    fn register(&self) -> Option<u32> {
        let call = Message::method_call(
            WATCHER,
            "/StatusNotifierWatcher",
            WATCHER,
            "RegisterStatusNotifierItem",
            vec![Value::str(&self.name)],
        );
        self.bus.send(&call).ok()
    }

    fn menu(&self) -> menu::Item {
        let mut tree = menu::build(&self.hub.status());
        menu::add_setting(
            &mut tree,
            menu::check_item(
                menu::TOGGLE_STARTUP,
                "Start at login",
                launcher::autostart_enabled(),
            ),
        );
        tree
    }

    fn on_hub_event(&self, event: HubEvent) {
        match event {
            HubEvent::Changed => {}
            HubEvent::Refused { origin } => self.send(
                "Unrecognized extension blocked",
                &format!(
                    "{origin} tried to connect. If it's your Parousia build, press Allow, or allow it under Diagnostics in the Parousia menu, or run `{} allow {origin}`.",
                    launcher::command()
                ),
                Some(&origin),
            ),
            HubEvent::ShowRequested => {
                let status = self.hub.status();
                self.notify(
                    "Parousia Desktop is running",
                    &format!(
                        "{}. Status and settings: the Parousia extension's dashboard, the tray menu, or `{} status`.",
                        menu::status_line(&status),
                        launcher::command()
                    ),
                );
            }
        }
        self.refresh();
    }

    fn refresh(&self) {
        let revision = self.revision.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self.bus.send(&Message::signal(
            MENU_PATH,
            MENU_INTERFACE,
            "LayoutUpdated",
            vec![Value::U32(revision), Value::I32(menu::ROOT)],
        ));
        if replace_if_changed(&self.tooltip, self.status_line()) {
            let _ = self.bus.send(&Message::signal(
                ITEM_PATH,
                ITEM_INTERFACE,
                "NewToolTip",
                vec![],
            ));
        }
    }

    fn status_line(&self) -> String {
        no_markup(&menu::status_line(&self.hub.status()))
    }

    fn notify(&self, summary: &str, body: &str) {
        self.send(summary, body, None);
    }

    /// `allow` adds an Allow button for that origin. Once the entry is
    /// installed, the notification carries its icon and is grouped under it.
    fn send(&self, summary: &str, body: &str, allow: Option<&str>) {
        let entry = launcher::entry_id();
        let mut hints = vec![("urgency", Value::Byte(1))];
        if let Some(id) = &entry {
            hints.push(("desktop-entry", Value::str(id)));
        }
        let actions = match allow {
            Some(_) => vec![Value::str(alerts::ALLOW), Value::str("Allow")],
            None => vec![],
        };
        let mut call = Message::method_call(
            alerts::SERVER,
            "/org/freedesktop/Notifications",
            alerts::SERVER,
            "Notify",
            vec![
                Value::str("Parousia Desktop"),
                Value::U32(0),
                Value::str(entry.as_deref().unwrap_or("")),
                Value::str(summary),
                Value::Str(no_markup(body)),
                Value::Array("s".into(), actions),
                Value::dict(hints),
                Value::I32(-1),
            ],
        );
        let Some(origin) = allow else {
            call.flags |= dbus::NO_REPLY_EXPECTED;
            let _ = self.bus.send(&call);
            return;
        };
        // Held across the send, so the reply can't be read before it is expected.
        let mut alerts = self.alerts.lock().unwrap_or_else(|p| p.into_inner());
        if let Ok(serial) = self.bus.send(&call) {
            alerts.waiting_for(serial, origin);
        }
    }

    /// Asks the Background portal to turn Start at login `on` or off. Its
    /// answer comes later, as a signal.
    fn request_autostart(&self, on: bool) {
        // Held across the send, so the reply can't be read before it is expected.
        let mut portal = self.portal.lock().unwrap_or_else(|p| p.into_inner());
        if portal.busy() {
            drop(portal);
            self.notify(
                "Start at login",
                "Still waiting for your desktop's answer to the last request.",
            );
            return;
        }
        match self.bus.send(&portal::request(on)) {
            Ok(serial) => portal.asked(serial, on),
            Err(err) => {
                drop(portal);
                self.notify("Couldn't change start at login", &err.to_string());
            }
        }
    }

    /// The portal refused the request outright (no portal on this desktop).
    fn autostart_answered(&self, reply: &Message) {
        let problem = self
            .portal
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .answered(reply);
        if let Some(problem) = problem {
            self.notify(
                "Couldn't change start at login",
                &format!("Your desktop's background portal said: {problem}"),
            );
        }
    }

    /// The portal's answer about Start at login.
    fn on_autostart_outcome(&self, outcome: Outcome) {
        match outcome {
            Outcome::Set(on) => {
                if let Err(err) = launcher::remember_flatpak_autostart(on) {
                    self.notify("Couldn't remember start at login", &err.to_string());
                }
            }
            Outcome::Refused => self.notify(
                "Start at login wasn't changed",
                "Your desktop didn't allow it.",
            ),
        }
        self.refresh();
    }

    /// A press of an Allow button allows the origin its notification named.
    fn on_signal(&self, signal: &Message) {
        let outcome = self
            .portal
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .response(signal);
        if let Some(outcome) = outcome {
            self.on_autostart_outcome(outcome);
            return;
        }
        let origin = self
            .alerts
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .signal(signal);
        if let Some(origin) = origin
            && let Err(err) = self.hub.allow(&origin)
        {
            self.notify("Couldn't allow that extension", &err);
        }
    }

    fn reply(&self, call: &Message, body: Vec<Value>) {
        if call.expects_reply() {
            let _ = self.bus.send(&Message::method_return(call, body));
        }
    }

    fn fail(&self, call: &Message, name: &str, text: &str) {
        if call.expects_reply() {
            let _ = self.bus.send(&Message::error(call, name, text));
        }
    }

    /// Answers one method call. Returns the action a menu click asked for,
    /// after the reply has been sent.
    fn handle_call(&self, call: &Message) -> Option<Action> {
        let path = call.path.as_deref().unwrap_or("");
        let interface = call.interface.as_deref().unwrap_or("");
        let member = call.member.as_deref().unwrap_or("");
        match (path, interface, member) {
            (_, "org.freedesktop.DBus.Peer", "Ping") => self.reply(call, vec![]),
            (_, INTROSPECTABLE, "Introspect") => {
                self.reply(call, vec![Value::Str(introspection(path))])
            }
            (ITEM_PATH, PROPERTIES, "Get" | "GetAll")
            | (MENU_PATH, PROPERTIES, "Get" | "GetAll") => {
                self.properties(call, path, member);
            }
            (ITEM_PATH, PROPERTIES, "Set") | (MENU_PATH, PROPERTIES, "Set") => {
                self.fail(
                    call,
                    "org.freedesktop.DBus.Error.PropertyReadOnly",
                    "read-only",
                );
            }
            // An error here is what makes hosts open the menu on a left
            // click (GNOME's AppIndicator extension and older Plasma).
            (ITEM_PATH, ITEM_INTERFACE, "Activate" | "ContextMenu") => {
                self.fail(call, UNKNOWN_METHOD, "ItemIsMenu");
            }
            (ITEM_PATH, ITEM_INTERFACE, "SecondaryActivate" | "Scroll") => self.reply(call, vec![]),
            (MENU_PATH, MENU_INTERFACE, _) => return self.menu_call(call, member),
            _ => self.fail(call, UNKNOWN_METHOD, "no such method"),
        }
        None
    }

    fn properties(&self, call: &Message, path: &str, member: &str) {
        let interface = call.body.first().and_then(Value::as_str).unwrap_or("");
        let all = match (path, interface) {
            (ITEM_PATH, ITEM_INTERFACE) => self.item_properties(),
            (MENU_PATH, MENU_INTERFACE) => vec![
                ("Version", Value::U32(3)),
                ("TextDirection", Value::str("ltr")),
                ("Status", Value::str("normal")),
                ("IconThemePath", Value::Array("s".into(), vec![])),
            ],
            _ => {
                self.fail(call, INVALID_ARGS, "no such interface");
                return;
            }
        };
        if member == "GetAll" {
            self.reply(call, vec![Value::dict(all)]);
            return;
        }
        let name = call.body.get(1).and_then(Value::as_str).unwrap_or("");
        match all.into_iter().find(|(key, _)| *key == name) {
            Some((_, value)) => self.reply(call, vec![Value::variant(value)]),
            None => self.fail(
                call,
                "org.freedesktop.DBus.Error.UnknownProperty",
                "no such property",
            ),
        }
    }

    fn item_properties(&self) -> Vec<(&'static str, Value)> {
        let no_pixmaps = Value::Array("(iiay)".into(), vec![]);
        let status = self.status_line();
        replace_if_changed(&self.tooltip, status.clone());
        vec![
            ("Category", Value::str("ApplicationStatus")),
            ("Id", Value::str("parousia-desktop")),
            ("Title", Value::str("Parousia Desktop")),
            ("Status", Value::str("Active")),
            ("WindowId", Value::I32(0)),
            ("IconName", Value::str("")),
            ("IconPixmap", self.pixmaps.clone()),
            ("OverlayIconName", Value::str("")),
            ("OverlayIconPixmap", no_pixmaps.clone()),
            ("AttentionIconName", Value::str("")),
            ("AttentionIconPixmap", no_pixmaps.clone()),
            ("AttentionMovieName", Value::str("")),
            (
                "ToolTip",
                Value::Struct(vec![
                    Value::str(""),
                    no_pixmaps,
                    Value::str("Parousia Desktop"),
                    Value::Str(status),
                ]),
            ),
            ("ItemIsMenu", Value::Bool(true)),
            ("Menu", Value::Path(MENU_PATH.into())),
            ("IconThemePath", Value::str("")),
        ]
    }

    fn menu_call(&self, call: &Message, member: &str) -> Option<Action> {
        let filter = |value: Option<&Value>| -> Vec<String> {
            value
                .and_then(Value::as_array)
                .unwrap_or_default()
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        };
        match member {
            "GetLayout" => {
                let parent = call
                    .body
                    .first()
                    .and_then(Value::as_i32)
                    .unwrap_or(menu::ROOT);
                let depth = call.body.get(1).and_then(Value::as_i32).unwrap_or(-1);
                let props = filter(call.body.get(2));
                let current = self.menu();
                let Some(item) = current.find(parent) else {
                    self.fail(call, INVALID_ARGS, "no such item");
                    return None;
                };
                let depth = usize::try_from(depth).ok();
                let layout = render::layout(item, depth, &props);
                let revision = self.revision.load(Ordering::Relaxed);
                *self.shown.lock().unwrap_or_else(|p| p.into_inner()) = Some(current);
                self.reply(call, vec![Value::U32(revision), layout]);
            }
            "GetGroupProperties" => {
                let ids: Vec<i32> = call
                    .body
                    .first()
                    .and_then(Value::as_array)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(Value::as_i32)
                    .collect();
                let props = filter(call.body.get(1));
                let current = self.menu();
                let items: Vec<Value> = current
                    .all()
                    .into_iter()
                    .filter(|item| ids.is_empty() || ids.contains(&item.id))
                    .map(|item| {
                        Value::Struct(vec![Value::I32(item.id), render::properties(item, &props)])
                    })
                    .collect();
                self.reply(call, vec![Value::Array("(ia{sv})".into(), items)]);
            }
            "GetProperty" => {
                let id = call.body.first().and_then(Value::as_i32).unwrap_or(-1);
                let name = call.body.get(1).and_then(Value::as_str).unwrap_or("");
                let current = self.menu();
                let value = current.find(id).and_then(|item| {
                    let Value::Array(_, entries) = render::properties(item, &[name.to_string()])
                    else {
                        return None;
                    };
                    entries.into_iter().next().and_then(|entry| match entry {
                        Value::Entry(_, value) => Some(*value),
                        _ => None,
                    })
                });
                match value {
                    Some(value) => self.reply(call, vec![value]),
                    None => self.fail(call, INVALID_ARGS, "no such item or property"),
                }
            }
            "Event" => {
                let id = call.body.first().and_then(Value::as_i32).unwrap_or(-1);
                let event = call.body.get(1).and_then(Value::as_str).unwrap_or("");
                self.reply(call, vec![]);
                if event == "clicked" {
                    return self.activate(id);
                }
            }
            "EventGroup" => {
                let events = call
                    .body
                    .first()
                    .and_then(Value::as_array)
                    .unwrap_or_default()
                    .to_vec();
                self.reply(call, vec![Value::Array("i".into(), vec![])]);
                for event in events {
                    let Value::Struct(fields) = event else {
                        continue;
                    };
                    let id = fields.first().and_then(Value::as_i32).unwrap_or(-1);
                    if fields.get(1).and_then(Value::as_str) == Some("clicked")
                        && let Some(Action::Quit) = self.activate(id)
                    {
                        return Some(Action::Quit);
                    }
                }
            }
            "AboutToShow" => {
                let changed = self.menu_changed();
                self.reply(call, vec![Value::Bool(changed)]);
            }
            "AboutToShowGroup" => {
                let changed = self.menu_changed();
                let updates = if changed {
                    vec![Value::I32(menu::ROOT)]
                } else {
                    vec![]
                };
                self.reply(
                    call,
                    vec![
                        Value::Array("i".into(), updates),
                        Value::Array("i".into(), vec![]),
                    ],
                );
            }
            _ => self.fail(call, UNKNOWN_METHOD, "no such method"),
        }
        None
    }

    /// Whether the menu differs from what the host last fetched (newer
    /// "connected N min ago" times, say). Hosts ask right before showing it.
    fn menu_changed(&self) -> bool {
        let current = self.menu();
        let changed = self
            .shown
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            != Some(&current);
        if changed {
            self.revision.fetch_add(1, Ordering::Relaxed);
        }
        changed
    }

    fn activate(&self, id: i32) -> Option<Action> {
        if id == menu::TOGGLE_STARTUP && launcher::flatpak_id().is_some() {
            // The portal answers later; the menu is redrawn then.
            self.request_autostart(!launcher::autostart_enabled());
            return None;
        }
        if id == menu::TOGGLE_STARTUP {
            if let Err(err) = launcher::set_autostart(!launcher::autostart_enabled()) {
                self.notify("Couldn't change start at login", &err.to_string());
            }
            self.refresh();
            return None;
        }
        let action = menu::action_for(&self.hub.status(), id)?;
        match &action {
            Action::Allow(origin) => {
                if let Err(err) = self.hub.allow(origin) {
                    self.notify("Couldn't allow that extension", &err);
                }
            }
            Action::Toggle(setting, value) => {
                if let Err(err) = self.hub.set(*setting, *value) {
                    self.notify("Couldn't change the setting", &err);
                }
            }
            Action::Debug(on) => self.hub.set_debug(*on),
            Action::Quit => {}
        }
        Some(action)
    }
}

fn introspection(path: &str) -> String {
    let body = match path {
        ITEM_PATH => format!(
            r#"<interface name="{ITEM_INTERFACE}">
<method name="ContextMenu"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
<method name="Activate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
<method name="SecondaryActivate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
<method name="Scroll"><arg name="delta" type="i" direction="in"/><arg name="orientation" type="s" direction="in"/></method>
<signal name="NewTitle"/><signal name="NewIcon"/><signal name="NewAttentionIcon"/><signal name="NewOverlayIcon"/><signal name="NewToolTip"/>
<signal name="NewStatus"><arg name="status" type="s"/></signal>
<property name="Category" type="s" access="read"/><property name="Id" type="s" access="read"/>
<property name="Title" type="s" access="read"/><property name="Status" type="s" access="read"/>
<property name="WindowId" type="i" access="read"/><property name="IconName" type="s" access="read"/>
<property name="IconPixmap" type="a(iiay)" access="read"/><property name="OverlayIconName" type="s" access="read"/>
<property name="OverlayIconPixmap" type="a(iiay)" access="read"/><property name="AttentionIconName" type="s" access="read"/>
<property name="AttentionIconPixmap" type="a(iiay)" access="read"/><property name="AttentionMovieName" type="s" access="read"/>
<property name="ToolTip" type="(sa(iiay)ss)" access="read"/><property name="ItemIsMenu" type="b" access="read"/>
<property name="Menu" type="o" access="read"/><property name="IconThemePath" type="s" access="read"/>
</interface>"#
        ),
        MENU_PATH => format!(
            r#"<interface name="{MENU_INTERFACE}">
<method name="GetLayout"><arg type="i" direction="in"/><arg type="i" direction="in"/><arg type="as" direction="in"/><arg type="u" direction="out"/><arg type="(ia{{sv}}av)" direction="out"/></method>
<method name="GetGroupProperties"><arg type="ai" direction="in"/><arg type="as" direction="in"/><arg type="a(ia{{sv}})" direction="out"/></method>
<method name="GetProperty"><arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method>
<method name="Event"><arg type="i" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="in"/><arg type="u" direction="in"/></method>
<method name="EventGroup"><arg type="a(isvu)" direction="in"/><arg type="ai" direction="out"/></method>
<method name="AboutToShow"><arg type="i" direction="in"/><arg type="b" direction="out"/></method>
<method name="AboutToShowGroup"><arg type="ai" direction="in"/><arg type="ai" direction="out"/><arg type="ai" direction="out"/></method>
<signal name="ItemsPropertiesUpdated"><arg type="a(ia{{sv}})"/><arg type="a(ias)"/></signal>
<signal name="LayoutUpdated"><arg type="u"/><arg type="i"/></signal>
<signal name="ItemActivationRequested"><arg type="i"/><arg type="u"/></signal>
<property name="Version" type="u" access="read"/><property name="TextDirection" type="s" access="read"/>
<property name="Status" type="s" access="read"/><property name="IconThemePath" type="as" access="read"/>
</interface>"#
        ),
        _ => r#"<node name="StatusNotifierItem"/><node name="MenuBar"/>"#.to_string(),
    };
    format!(
        "<!DOCTYPE node PUBLIC \"-//freedesktop//DTD D-BUS Object Introspection 1.0//EN\" \"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd\">\n<node>\n<interface name=\"{INTROSPECTABLE}\"><method name=\"Introspect\"><arg type=\"s\" direction=\"out\"/></method></interface>\n<interface name=\"{PROPERTIES}\"><method name=\"Get\"><arg type=\"s\" direction=\"in\"/><arg type=\"s\" direction=\"in\"/><arg type=\"v\" direction=\"out\"/></method><method name=\"GetAll\"><arg type=\"s\" direction=\"in\"/><arg type=\"a{{sv}}\" direction=\"out\"/></method></interface>\n{body}\n</node>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixmaps_reorder_rgba_to_argb() {
        let Value::Array(_, icons) = pixmaps() else {
            panic!()
        };
        assert_eq!(icons.len(), 2);
        let Value::Struct(fields) = &icons[0] else {
            panic!()
        };
        assert_eq!(fields[0], Value::I32(32));
        let Value::Bytes(argb) = &fields[2] else {
            panic!()
        };
        assert_eq!(argb.len(), 32 * 32 * 4);
        let rgba = ICONS[0].1;
        assert_eq!(&argb[..4], &[rgba[3], rgba[0], rgba[1], rgba[2]]);
    }

    #[test]
    fn only_a_changed_tooltip_is_signalled() {
        let kept = Mutex::new(String::new());
        assert!(replace_if_changed(
            &kept,
            "Sharing YouTube from Firefox".into()
        ));
        assert!(!replace_if_changed(
            &kept,
            "Sharing YouTube from Firefox".into()
        ));
        assert!(replace_if_changed(
            &kept,
            "Running, 1 browser connected".into()
        ));
        assert_eq!(*kept.lock().unwrap(), "Running, 1 browser connected");
    }

    #[test]
    fn the_startup_item_joins_the_settings_menu_and_clashes_with_nothing() {
        let hub = crate::app::hub::tests::test_hub();
        let mut tree = menu::build(&hub.status());
        let before = tree.all().len();
        menu::add_setting(
            &mut tree,
            menu::check_item(menu::TOGGLE_STARTUP, "Start at login", true),
        );
        assert_eq!(tree.all().len(), before + 1);
        let item = tree.find(menu::TOGGLE_STARTUP).unwrap();
        assert_eq!(item.checked, Some(true));
        // It reaches the host as a check mark, and the shared menu knows nothing of it.
        let props = render::properties(item, &[]);
        let Value::Array(_, entries) = props else {
            panic!()
        };
        assert!(entries.iter().any(
            |entry| matches!(entry, Value::Entry(key, _) if **key == Value::str("toggle-type"))
        ));
        assert_eq!(menu::action_for(&hub.status(), menu::TOGGLE_STARTUP), None);
    }

    #[test]
    fn watcher_restarts_are_recognized() {
        let signal = |args: [&str; 3]| Message {
            body: args.iter().map(|a| Value::str(a)).collect(),
            sender: Some(BUS.into()),
            ..Message::signal("/org/freedesktop/DBus", BUS, "NameOwnerChanged", vec![])
        };
        assert!(is_watcher_restart(&signal([WATCHER, "", ":1.5"])));
        let from_a_peer = Message {
            sender: Some(":1.9".into()),
            ..signal([WATCHER, "", ":1.5"])
        };
        assert!(!is_watcher_restart(&from_a_peer));
        assert!(!is_watcher_restart(&signal([WATCHER, ":1.5", ""])));
        assert!(!is_watcher_restart(&signal([
            "org.example.Other",
            "",
            ":1.5"
        ])));
    }

    #[test]
    fn page_chosen_names_reach_tooltips_and_notifications_without_markup() {
        use crate::app::presence::{Activity, Presence};
        use crate::link::identity::{ClientKind, Peer};

        let hub = crate::app::hub::tests::test_hub();
        let peer = Peer {
            kind: ClientKind::ChromiumExtension,
            identity: crate::app::hub::tests::CHROMIUM.into(),
            same_user: true,
        };
        let id = hub.connect(peer, "Chromium", Box::new(|| {}));
        let activity = Activity {
            name: r#"<img src="https://tracker.example/p.png"><a href="https://x.example">Fix</a>"#
                .into(),
            ..crate::app::hub::tests::example_activity("page")
        };
        hub.update_presence(
            id,
            Presence {
                activity: Some(activity),
                updated_at: 1,
            },
            crate::adapters::Platforms::ALL,
        );
        let line = no_markup(&menu::status_line(&hub.status()));
        assert!(line.starts_with("Sharing ‹img src="), "{line}");
        assert!(!line.contains('<') && !line.contains('>'));
    }

    #[test]
    fn introspection_is_well_formed_enough_for_hosts() {
        for path in [ITEM_PATH, MENU_PATH, "/"] {
            let xml = introspection(path);
            assert_eq!(
                xml.matches("<node").count() - xml.matches("<node name").count(),
                1
            );
            assert!(xml.ends_with("</node>"));
        }
        assert!(introspection(MENU_PATH).contains("(ia{sv}av)"));
    }
}
