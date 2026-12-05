//! Notifications with an Allow button, and the origin each one is for. The
//! server numbers a notification only in its reply to `Notify`, and reports a
//! press as a signal naming that number, so the call's serial stands in until
//! the reply arrives.
//!
//! The signals come from this user's own session bus, where anything can
//! already run `Parousia-Desktop allow`, so a forged one gains nothing.

use super::dbus::{Kind, Message, Value};

/// The server's name and its interface are the same string.
pub const SERVER: &str = "org.freedesktop.Notifications";
/// The action key the Allow button reports.
pub const ALLOW: &str = "allow";
/// More than anyone leaves unanswered; the oldest are forgotten first.
const MAX: usize = 8;

#[derive(Default)]
pub struct Alerts {
    /// The serial of the `Notify` call, and the origin it is for.
    waiting: Vec<(u32, String)>,
    /// The server's number for the notification, and the origin it is for.
    shown: Vec<(u32, String)>,
}

fn keep(list: &mut Vec<(u32, String)>, entry: (u32, String)) {
    if list.len() == MAX {
        list.remove(0);
    }
    list.push(entry);
}

impl Alerts {
    pub fn waiting_for(&mut self, serial: u32, origin: &str) {
        keep(&mut self.waiting, (serial, origin.to_string()));
    }

    /// A reply to some call of ours: if it is for a waiting alert, gives it the
    /// server's number, or drops it when the call failed.
    pub fn answered(&mut self, reply: &Message) {
        let Some(at) = reply.reply_serial.and_then(|serial| {
            self.waiting
                .iter()
                .position(|(waiting, _)| *waiting == serial)
        }) else {
            return;
        };
        let (_, origin) = self.waiting.remove(at);
        if reply.kind == Kind::MethodReturn
            && let Some(id) = reply.body.first().and_then(Value::as_u32)
        {
            keep(&mut self.shown, (id, origin));
        }
    }

    /// A signal from the server. Returns the origin to allow when it is the
    /// Allow button of one of these notifications; a closed one is forgotten.
    pub fn signal(&mut self, signal: &Message) -> Option<String> {
        if signal.interface.as_deref() != Some(SERVER) {
            return None;
        }
        let id = signal.body.first().and_then(Value::as_u32)?;
        let at = self.shown.iter().position(|(shown, _)| *shown == id)?;
        match signal.member.as_deref() {
            Some("ActionInvoked") if signal.body.get(1).and_then(Value::as_str) == Some(ALLOW) => {
                Some(self.shown.remove(at).1)
            }
            Some("NotificationClosed") => {
                self.shown.remove(at);
                None
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: &str = "moz-extension://2c127fa4-62c7-7e4f-90e5-472b45eecfdc";

    fn call(serial: u32) -> Message {
        Message {
            serial,
            ..Message::method_call(
                SERVER,
                "/org/freedesktop/Notifications",
                SERVER,
                "Notify",
                vec![],
            )
        }
    }

    fn reply(serial: u32, id: u32) -> Message {
        Message::method_return(&call(serial), vec![Value::U32(id)])
    }

    fn signal(member: &str, id: u32, action: &str) -> Message {
        let body = match member {
            "ActionInvoked" => vec![Value::U32(id), Value::str(action)],
            _ => vec![Value::U32(id), Value::U32(2)],
        };
        Message::signal("/org/freedesktop/Notifications", SERVER, member, body)
    }

    fn shown(id: u32) -> Alerts {
        let mut alerts = Alerts::default();
        alerts.waiting_for(7, ORIGIN);
        alerts.answered(&reply(7, id));
        alerts
    }

    #[test]
    fn pressing_allow_names_the_origin_once() {
        let mut alerts = shown(42);
        assert_eq!(
            alerts.signal(&signal("ActionInvoked", 42, "allow")),
            Some(ORIGIN.to_string())
        );
        assert_eq!(alerts.signal(&signal("ActionInvoked", 42, "allow")), None);
    }

    #[test]
    fn other_notifications_and_other_actions_are_not_ours() {
        let mut alerts = shown(42);
        assert_eq!(alerts.signal(&signal("ActionInvoked", 43, "allow")), None);
        assert_eq!(alerts.signal(&signal("ActionInvoked", 42, "default")), None);
        // Still there for the real press.
        assert!(
            alerts
                .signal(&signal("ActionInvoked", 42, "allow"))
                .is_some()
        );
    }

    #[test]
    fn a_closed_notification_is_forgotten() {
        let mut alerts = shown(42);
        assert_eq!(alerts.signal(&signal("NotificationClosed", 42, "")), None);
        assert_eq!(alerts.signal(&signal("ActionInvoked", 42, "allow")), None);
    }

    #[test]
    fn a_signal_from_another_interface_is_ignored() {
        let mut alerts = shown(42);
        let other = Message::signal(
            "/x",
            "org.example.Other",
            "ActionInvoked",
            vec![Value::U32(42), Value::str("allow")],
        );
        assert_eq!(alerts.signal(&other), None);
    }

    #[test]
    fn a_failed_call_leaves_nothing_behind() {
        let mut alerts = Alerts::default();
        alerts.waiting_for(7, ORIGIN);
        alerts.answered(&Message::error(&call(7), "org.example.Error", "no server"));
        assert!(alerts.waiting.is_empty() && alerts.shown.is_empty());
    }

    #[test]
    fn a_reply_to_some_other_call_is_ignored() {
        let mut alerts = Alerts::default();
        alerts.waiting_for(7, ORIGIN);
        alerts.answered(&reply(8, 42));
        assert_eq!(alerts.waiting.len(), 1);
        assert!(alerts.shown.is_empty());
    }

    #[test]
    fn only_the_newest_few_are_kept() {
        let mut alerts = Alerts::default();
        for n in 0..(MAX as u32 + 3) {
            alerts.waiting_for(n, &format!("chrome-extension://{n}"));
            alerts.answered(&reply(n, 100 + n));
        }
        assert_eq!(alerts.shown.len(), MAX);
        assert_eq!(alerts.signal(&signal("ActionInvoked", 100, "allow")), None);
        assert!(
            alerts
                .signal(&signal("ActionInvoked", 100 + MAX as u32 + 2, "allow"))
                .is_some()
        );
    }
}
