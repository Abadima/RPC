//! Start at login in a Flatpak. The sandbox's autostart folder isn't the
//! session's, so the Background portal writes the entry instead: it asks the
//! desktop (GNOME asks the person), then answers a while later with a
//! `Response` signal. Only one request is open at a time, so the next
//! `Response` this connection gets is the answer to it: the portal sends it to
//! the caller alone.
//!
//! The sandbox can't read the entry the portal wrote, so what the answer said
//! is kept in `launcher::remember_flatpak_autostart`.

use std::time::{Duration, Instant};

use super::dbus::{Kind, Message, Value};

const DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.portal.Background";
/// The interface of a request's answer.
pub const REQUEST: &str = "org.freedesktop.portal.Request";
/// Longer than anyone takes over a prompt; after it a lost answer doesn't block another try.
const PATIENCE: Duration = Duration::from_secs(120);

/// What the portal decided.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Start at login is now on or off, as the portal says.
    Set(bool),
    /// The person said no, or closed the prompt.
    Refused,
}

#[derive(Default)]
pub struct Portal {
    /// The serial of the call, what it asked for, and when.
    open: Option<(u32, bool, Instant)>,
}

/// The request for Start at login to be `on` or off.
pub fn request(on: bool) -> Message {
    Message::method_call(
        DESTINATION,
        PATH,
        INTERFACE,
        "RequestBackground",
        vec![
            // No window to attach a prompt to.
            Value::str(""),
            Value::dict(vec![
                (
                    "reason",
                    Value::str("Start Parousia Desktop when you log in"),
                ),
                ("autostart", Value::Bool(on)),
                ("dbus-activatable", Value::Bool(false)),
            ]),
        ],
    )
}

impl Portal {
    pub fn busy(&self) -> bool {
        self.open
            .is_some_and(|(_, _, since)| since.elapsed() < PATIENCE)
    }

    /// The call that asked for `on` went out with this serial.
    pub fn asked(&mut self, serial: u32, on: bool) {
        self.open = Some((serial, on, Instant::now()));
    }

    /// A reply to some call of ours: when it is the request's and the portal
    /// refused it (no portal, or a desktop without one), says why.
    pub fn answered(&mut self, reply: &Message) -> Option<String> {
        let (serial, _, _) = self.open?;
        if reply.reply_serial != Some(serial) || reply.kind != Kind::Error {
            return None;
        }
        self.open = None;
        Some(reply.body.first().and_then(Value::as_str).map_or_else(
            || "the portal refused the request".to_string(),
            |text| text.chars().take(200).collect(),
        ))
    }

    /// The portal's answer, when `signal` is one and a request is open.
    pub fn response(&mut self, signal: &Message) -> Option<Outcome> {
        if signal.interface.as_deref() != Some(REQUEST)
            || signal.member.as_deref() != Some("Response")
        {
            return None;
        }
        let (_, asked, _) = self.open.take()?;
        let granted = signal.body.first().and_then(Value::as_u32) == Some(0);
        if !granted {
            return Some(Outcome::Refused);
        }
        // What the portal did, which is what was asked unless it says otherwise.
        let done = signal
            .body
            .get(1)
            .and_then(Value::as_array)
            .and_then(|results| {
                results.iter().find_map(|entry| match entry {
                    Value::Entry(key, value) if key.as_str() == Some("autostart") => match &**value
                    {
                        Value::Variant(inner) => match **inner {
                            Value::Bool(on) => Some(on),
                            _ => None,
                        },
                        _ => None,
                    },
                    _ => None,
                })
            })
            .unwrap_or(asked);
        Some(Outcome::Set(done))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(serial: u32) -> Message {
        Message {
            serial,
            ..request(true)
        }
    }

    fn response(code: u32, autostart: Option<bool>) -> Message {
        let results = match autostart {
            Some(on) => Value::dict(vec![("autostart", Value::Bool(on))]),
            None => Value::dict(vec![]),
        };
        Message::signal(
            "/org/freedesktop/portal/desktop/request/1_2/t",
            REQUEST,
            "Response",
            vec![Value::U32(code), results],
        )
    }

    #[test]
    fn the_request_names_autostart_and_has_no_window() {
        let message = request(true);
        assert_eq!(message.member.as_deref(), Some("RequestBackground"));
        assert_eq!(message.body.first().and_then(Value::as_str), Some(""));
        let Some(Value::Array(_, options)) = message.body.get(1) else {
            panic!("no options");
        };
        let autostart = options.iter().any(|entry| {
            matches!(entry, Value::Entry(key, value)
                if key.as_str() == Some("autostart")
                    && **value == Value::variant(Value::Bool(true)))
        });
        assert!(autostart);
    }

    #[test]
    fn what_the_portal_says_was_done_is_what_is_kept() {
        let mut portal = Portal::default();
        portal.asked(7, true);
        assert!(portal.busy());
        assert_eq!(
            portal.response(&response(0, Some(true))),
            Some(Outcome::Set(true))
        );
        assert!(!portal.busy());

        portal.asked(8, true);
        // Granted, but not turned on: believe it.
        assert_eq!(
            portal.response(&response(0, Some(false))),
            Some(Outcome::Set(false))
        );
        // No word of what was done: what was asked.
        portal.asked(9, false);
        assert_eq!(
            portal.response(&response(0, None)),
            Some(Outcome::Set(false))
        );
    }

    #[test]
    fn a_no_or_a_closed_prompt_changes_nothing() {
        let mut portal = Portal::default();
        for code in [1, 2] {
            portal.asked(7, true);
            assert_eq!(
                portal.response(&response(code, None)),
                Some(Outcome::Refused)
            );
        }
    }

    #[test]
    fn an_answer_nobody_asked_for_is_ignored() {
        let mut portal = Portal::default();
        assert_eq!(portal.response(&response(0, Some(true))), None);
        portal.asked(7, true);
        let other = Message::signal("/x", "org.example.Other", "Response", vec![Value::U32(0)]);
        assert_eq!(portal.response(&other), None);
        assert!(portal.busy());
    }

    #[test]
    fn a_refused_call_says_why_and_frees_the_next() {
        let mut portal = Portal::default();
        portal.asked(7, true);
        // A reply to something else.
        assert_eq!(
            portal.answered(&Message::error(&call(8), "org.example.Error", "x")),
            None
        );
        assert!(portal.busy());
        let why = portal.answered(&Message::error(
            &call(7),
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "The name is not activatable",
        ));
        assert!(why.is_some());
        assert!(!portal.busy());
    }

    #[test]
    fn a_lost_answer_does_not_block_for_ever() {
        let mut portal = Portal::default();
        // Skipped on a machine that has been up for less than the wait.
        let Some(long_ago) = Instant::now().checked_sub(PATIENCE + Duration::from_secs(1)) else {
            return;
        };
        portal.open = Some((7, true, long_ago));
        assert!(!portal.busy());
    }
}
