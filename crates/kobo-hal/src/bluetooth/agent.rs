//! One system bus connection for one pairing. The firmware associates both
//! registration and the answer with the unique name on that connection.
//! Running dbus-send once for each cannot answer a pairing request.

use super::{classify_error, DeviceError, Pairing, BLUEZ_BUS, MTK_BUS};
use nix::sys::socket::UnixAddr;
use rustbus::connection::{Error, Timeout};
use rustbus::message_builder::MarshalledMessage as Message;
use rustbus::wire::unmarshal::traits::Variant;
use rustbus::wire::ObjectPath;
use rustbus::{standard_messages, DuplexConn, MessageBuilder, MessageType};
use std::collections::HashMap;
use std::time::{Duration, Instant};

const PATH: &str = "/com/cobalt/Pairing";
const MANAGER: &str = "com.kobo.bluetooth.BroadcastAgentManager1";
const AGENT: &str = "com.kobo.bluetooth.BroadcastAgent1";
const DEVICE: &str = "org.bluez.Device1";
const CALL: Duration = Duration::from_secs(3);
const LIMIT: Duration = Duration::from_secs(50);
const TICK: Duration = Duration::from_millis(120);

fn backend<T>(_: T) -> DeviceError {
    DeviceError::Backend
}

fn call(bus: &str, path: &str, interface: &str, method: &str) -> Message {
    MessageBuilder::new()
        .call(method)
        .at(bus)
        .on(path)
        .with_interface(interface)
        .build()
}

fn exchange(bus: &mut DuplexConn, msg: &Message) -> Result<Message, DeviceError> {
    let serial = bus.send.send_message_write_all(msg).map_err(backend)?;
    let deadline = Instant::now() + CALL;
    loop {
        let left = deadline
            .checked_duration_since(Instant::now())
            .ok_or(DeviceError::TimedOut)?;
        let reply = bus
            .recv
            .get_next_message(Timeout::Duration(left))
            .map_err(backend)?;
        if reply.dynheader.response_serial == Some(serial)
            && matches!(reply.typ, MessageType::Reply | MessageType::Error)
        {
            return Ok(reply);
        }
    }
}

fn check(reply: &Message) -> Result<(), DeviceError> {
    if reply.typ == MessageType::Error {
        Err(classify_error(
            reply.dynheader.error_name.as_deref().unwrap_or_default(),
        ))
    } else {
        Ok(())
    }
}

fn registration(mtk: bool, register: bool, path: &str) -> Result<Message, DeviceError> {
    let mut msg = call(
        if mtk { MTK_BUS } else { BLUEZ_BUS },
        "/org/bluez",
        if mtk {
            MANAGER
        } else {
            "org.bluez.AgentManager1"
        },
        if register {
            "RegisterAgent"
        } else {
            "UnregisterAgent"
        },
    );
    msg.body
        .push_param(ObjectPath::new(path).map_err(backend)?)
        .map_err(backend)?;
    if register {
        msg.body.push_param("DisplayYesNo").map_err(backend)?;
    }
    Ok(msg)
}

pub(super) fn pair(
    mtk: bool,
    path: &str,
    mut ask: impl FnMut(Pairing<'_>) -> bool,
) -> Result<(), DeviceError> {
    let addr = UnixAddr::new("/var/run/dbus/system_bus_socket").map_err(backend)?;
    let mut bus = DuplexConn::connect_to_bus(addr, false).map_err(backend)?;
    bus.send_hello(Timeout::Duration(CALL)).map_err(backend)?;
    if mtk {
        let rule =
            format!("type='signal',sender='{MTK_BUS}',interface='{MANAGER}',path='/org/bluez'");
        check(&exchange(&mut bus, &standard_messages::add_match(&rule))?)?;
    }
    let register = registration(mtk, true, PATH)?;
    let mut reply = exchange(&mut bus, &register)?;
    // Nickel is gone by the time Cobalt owns the panel, but on the Clara
    // its registration survives its bus connection.
    if mtk
        && reply.typ == MessageType::Error
        && reply.body.parser().get::<&str>() == Ok("call .UnregisterAgent first")
    {
        check(&exchange(
            &mut bus,
            &registration(true, false, "/com/kobo/bluetooth/Agent")?,
        )?)?;
        reply = exchange(&mut bus, &register)?;
    }
    check(&reply)?;
    let owner = reply
        .dynheader
        .sender
        .as_deref()
        .ok_or(DeviceError::Backend)?;
    let result = run(&mut bus, owner, mtk, path, &mut ask);
    if result.is_err() {
        let _ = exchange(&mut bus, &call(owner, path, DEVICE, "CancelPairing"));
    }
    let _ = exchange(&mut bus, &registration(mtk, false, PATH)?);
    result
}

// Pair may return before the first request for a code. On MediaTek the
// temporary ACL already reads as paired and connected at that point.
fn run(
    bus: &mut DuplexConn,
    owner: &str,
    mtk: bool,
    path: &str,
    ask: &mut impl FnMut(Pairing<'_>) -> bool,
) -> Result<(), DeviceError> {
    let deadline = Instant::now() + LIMIT;
    let serial = bus
        .send
        .send_message_write_all(&call(owner, path, DEVICE, "Pair"))
        .map_err(backend)?;
    let mut answered = false;
    let mut poll = None;
    let mut next = Instant::now();
    let mut linked = false;
    let mut bonded = None;
    while Instant::now() < deadline {
        if !ask(Pairing::Waiting) {
            return Err(DeviceError::Authentication);
        }
        if answered && poll.is_none() && Instant::now() >= next {
            let mut get = call(owner, path, "org.freedesktop.DBus.Properties", "GetAll");
            get.body.push_param(DEVICE).map_err(backend)?;
            poll = Some(bus.send.send_message_write_all(&get).map_err(backend)?);
            next = Instant::now() + Duration::from_millis(300);
        }
        let msg = match bus.recv.get_next_message(Timeout::Duration(TICK)) {
            Ok(msg) => msg,
            Err(Error::TimedOut) => continue,
            Err(_) => return Err(DeviceError::Backend),
        };
        let hdr = &msg.dynheader;
        if hdr.sender.as_deref() != Some(owner) {
            continue;
        }
        if matches!(msg.typ, MessageType::Reply | MessageType::Error) {
            if hdr.response_serial == Some(serial) {
                check(&msg)?;
                answered = true;
            } else if poll.is_some() && hdr.response_serial == poll {
                poll = None;
                check(&msg)?;
                let values = msg
                    .body
                    .parser()
                    .get::<HashMap<&str, Variant>>()
                    .map_err(backend)?;
                let flag = |name| values.get(name).and_then(|v| v.get::<bool>().ok()) == Some(true);
                if flag("Paired") && (!mtk || flag("ServicesResolved")) {
                    // Let the temporary pairing link close before the app
                    // asks for the input or audio profile. Some accessories
                    // bring up their profile on this same link.
                    let since = bonded.get_or_insert_with(Instant::now);
                    if !mtk || !flag("Connected") || since.elapsed() >= Duration::from_secs(5) {
                        return Ok(());
                    }
                }
                if linked && !flag("Connected") && !flag("Paired") {
                    return Err(DeviceError::Authentication);
                }
                linked |= flag("Connected");
            }
        } else if request(&msg, mtk) {
            let response = answer(&msg, mtk, owner, path, ask)?;
            if let Some((response, accepted)) = response {
                bus.send
                    .send_message_write_all(&response)
                    .map_err(backend)?;
                if !accepted {
                    return Err(DeviceError::Authentication);
                }
            }
        }
    }
    Err(DeviceError::TimedOut)
}

fn request(msg: &Message, mtk: bool) -> bool {
    let h = &msg.dynheader;
    if mtk {
        msg.typ == MessageType::Signal
            && h.object.as_deref() == Some("/org/bluez")
            && h.interface.as_deref() == Some(MANAGER)
    } else {
        msg.typ == MessageType::Call
            && h.object.as_deref() == Some(PATH)
            && h.interface.as_deref() == Some("org.bluez.Agent1")
    }
}

fn answer(
    msg: &Message,
    mtk: bool,
    owner: &str,
    path: &str,
    ask: &mut impl FnMut(Pairing<'_>) -> bool,
) -> Result<Option<(Message, bool)>, DeviceError> {
    let h = &msg.dynheader;
    let member = h.member.as_deref().unwrap_or_default();
    if !mtk && matches!(member, "Release" | "Cancel") {
        return Ok(Some((h.make_response(), false)));
    }
    let mut parser = msg.body.parser();
    let device = parser.get::<ObjectPath<&str>>().map_err(backend)?;
    if device.as_ref() != path {
        // A broadcast for another device is never ours to confirm.
        return if mtk {
            Ok(None)
        } else {
            Ok(Some((rejected(msg), true)))
        };
    }
    if !mtk && matches!(member, "RequestPasskey" | "RequestPinCode") {
        let passkey = member == "RequestPasskey";
        let limit = if passkey { 6 } else { 16 };
        let mut digits = String::new();
        if !ask(Pairing::Enter {
            digits: &mut digits,
            limit,
        }) || digits.is_empty()
            || digits.len() > limit
            || !digits.bytes().all(|b| b.is_ascii_digit())
        {
            return Ok(Some((rejected(msg), false)));
        }
        let mut reply = h.make_response();
        if passkey {
            reply
                .body
                .push_param(digits.parse::<u32>().map_err(backend)?)
                .map_err(backend)?;
        } else {
            reply.body.push_param(digits).map_err(backend)?;
        }
        return Ok(Some((reply, true)));
    }
    let (signal, yes) = match member {
        "RequestConfirmation" | "DisplayPasskey" => {
            let code = parser.get::<u32>().map_err(backend)?;
            let digits = format!("{code:06}");
            let prompt = if member == "RequestConfirmation" {
                Pairing::Compare(&digits)
            } else {
                Pairing::Type(&digits)
            };
            ("RequestConfirmed", code <= 999_999 && ask(prompt))
        }
        "DisplayPinCode" => {
            let pin = parser.get::<&str>().map_err(backend)?;
            (
                "DisplayedPinCode",
                !pin.is_empty()
                    && pin.len() <= 16
                    && pin.bytes().all(|b| b.is_ascii_alphanumeric())
                    && ask(Pairing::Type(pin)),
            )
        }
        _ if mtk => return Ok(None),
        _ => return Ok(Some((rejected(msg), false))),
    };
    let reply = if mtk {
        let mut signal = MessageBuilder::new()
            .signal(AGENT, signal, PATH)
            .to(owner)
            .build();
        signal.body.push_param2(device, yes).map_err(backend)?;
        signal
    } else if yes {
        h.make_response()
    } else {
        rejected(msg)
    };
    Ok(Some((reply, yes)))
}

fn rejected(msg: &Message) -> Message {
    let mut reply = msg
        .dynheader
        .make_error_response("org.bluez.Error.Rejected", None);
    reply.typ = MessageType::Error;
    reply
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: &str = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF";

    fn challenge(member: &str) -> Message {
        let mut msg = MessageBuilder::new()
            .signal(MANAGER, member, "/org/bluez")
            .build();
        msg.body
            .push_param(ObjectPath::new(TARGET).unwrap())
            .unwrap();
        msg
    }

    #[test]
    fn comparison_waits_for_the_owner_and_keeps_leading_zeros() {
        let mut msg = challenge("RequestConfirmation");
        msg.body.push_param(501_u32).unwrap();
        for accept in [false, true] {
            let (reply, allowed) = answer(&msg, true, ":1.2", TARGET, &mut |prompt| {
                assert!(matches!(prompt, Pairing::Compare("000501")));
                accept
            })
            .unwrap()
            .unwrap();
            assert_eq!(allowed, accept);
            assert_eq!(reply.dynheader.member.as_deref(), Some("RequestConfirmed"));
            assert_eq!(reply.dynheader.destination.as_deref(), Some(":1.2"));
            assert_eq!(reply.dynheader.interface.as_deref(), Some(AGENT));
            let (id, yes) = reply
                .body
                .parser()
                .get2::<ObjectPath<&str>, bool>()
                .unwrap();
            assert_eq!(id.as_ref(), TARGET);
            assert_eq!(yes, accept);
        }
    }

    #[test]
    fn pin_is_displayed_only_for_the_selected_device() {
        let mut msg = challenge("DisplayPinCode");
        msg.body.push_param("0042").unwrap();
        assert!(request(&msg, true));
        assert!(answer(&msg, true, ":1.2", "/other", &mut |_| panic!())
            .unwrap()
            .is_none());
        let (reply, accepted) = answer(&msg, true, ":1.2", TARGET, &mut |prompt| {
            matches!(prompt, Pairing::Type("0042"))
        })
        .unwrap()
        .unwrap();
        assert!(accepted);
        assert_eq!(reply.dynheader.member.as_deref(), Some("DisplayedPinCode"));
        msg.dynheader.object = Some("/other".to_owned());
        assert!(!request(&msg, true));
    }

    #[test]
    fn bluez_gets_a_number_for_passkey_and_a_string_for_pin() {
        for member in ["RequestPasskey", "RequestPinCode"] {
            let mut msg = call(":1.2", PATH, "org.bluez.Agent1", member);
            msg.body
                .push_param(ObjectPath::new(TARGET).unwrap())
                .unwrap();
            assert!(request(&msg, false));
            let (reply, allowed) = answer(&msg, false, ":1.2", TARGET, &mut |prompt| {
                let Pairing::Enter { digits, .. } = prompt else {
                    panic!()
                };
                digits.push_str("003145");
                true
            })
            .unwrap()
            .unwrap();
            assert!(allowed);
            if member == "RequestPasskey" {
                assert_eq!(reply.body.parser().get::<u32>().unwrap(), 3145);
            } else {
                assert_eq!(reply.body.parser().get::<&str>().unwrap(), "003145");
            }
        }
    }
}
