//! PRIMARY can still belong to an inactive window. Ask AT-SPI for the actual
//! selection of a focused text control in the active window on X11 and Wayland.

use std::future::Future;

use async_io::Timer;
use futures_lite::future;
use serde::{de::DeserializeOwned, Serialize};
use zbus::zvariant::Type;
use zbus::{Connection, OwnedObjectPath};

use super::super::{Duration, Press, Result, MAX_CHARS, NO_SELECTION, STALE};

const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const TEXT: &str = "org.a11y.atspi.Text";
// AT-SPI2 wire values: low word of StateSet, and Role::PasswordText.
const ACTIVE: u32 = 1 << 1;
const FOCUSED: u32 = 1 << 12;
const PASSWORD_TEXT: u32 = 40;
const MAX_NODES: usize = 2048;

type Object = (String, OwnedObjectPath);

pub(super) fn selection(press: &Press) -> Result<String> {
    selection_from(press, Connection::session())
}

fn selection_from(
    press: &Press,
    session: impl Future<Output = zbus::Result<Connection>>,
) -> Result<String> {
    // zbus's `block_on` also drives the connections' I/O on this thread.
    zbus::block_on(future::or(
        async {
            let session = session.await.map_err(|_| NO_SELECTION)?;
            selected(session).await.ok_or(NO_SELECTION)
        },
        async {
            Timer::at(press.at + Duration::from_secs(2)).await;
            Err(STALE)
        },
    ))
}

async fn accessibility_bus(session: Connection) -> Option<Connection> {
    let address: String = session
        .call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.a11y.Bus"),
            "GetAddress",
            &(),
        )
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    zbus::connection::Builder::address(address.as_str())
        .build()
        .await
        .ok()
}

async fn call<T: DeserializeOwned + Type>(
    bus: &Connection,
    object: &Object,
    interface: &str,
    method: &str,
    args: &(impl Serialize + Type),
) -> Option<T> {
    let reply = bus.call_method(
        Some(object.0.as_str()),
        object.1.as_str(),
        Some(interface),
        method,
        args,
    );
    // One unresponsive background application must not consume the whole deadline.
    let message = future::or(async { reply.await.ok() }, async {
        Timer::after(Duration::from_millis(150)).await;
        None
    })
    .await?;
    message.body().deserialize().ok()
}

async fn children(bus: &Connection, node: &Object) -> Option<Vec<Object>> {
    call(bus, node, ACCESSIBLE, "GetChildren", &()).await
}

async fn has_state(bus: &Connection, node: &Object, flag: u32) -> bool {
    call::<Vec<u32>>(bus, node, ACCESSIBLE, "GetState", &())
        .await
        .and_then(|words| words.first().copied())
        .is_some_and(|bits| bits & flag != 0)
}

async fn active_window(bus: &Connection) -> Option<Object> {
    let root = (
        "org.a11y.atspi.Registry".to_owned(),
        OwnedObjectPath::try_from("/org/a11y/atspi/accessible/root").ok()?,
    );
    let mut active = None;
    for app in children(bus, &root).await? {
        let Some(windows) = children(bus, &app).await else {
            continue;
        };
        for window in windows {
            if has_state(bus, &window, ACTIVE).await && active.replace(window).is_some() {
                return None;
            }
        }
    }
    active
}

async fn focus(bus: &Connection, window: &Object) -> Option<Object> {
    let mut pending = children(bus, window).await?;
    for _ in 0..MAX_NODES {
        let node = pending.pop()?;
        if has_state(bus, &node, FOCUSED).await {
            return Some(node);
        }
        if let Some(nodes) = children(bus, &node).await {
            if nodes.len() + pending.len() > MAX_NODES {
                return None;
            }
            pending.extend(nodes);
        }
    }
    None
}

fn bounds((start, end): (i32, i32)) -> Option<(i32, i32)> {
    if start < 0 || end <= start || end - start > MAX_CHARS as i32 {
        return None;
    }
    Some((start, end))
}

async fn range(bus: &Connection, node: &Object) -> Option<(i32, i32)> {
    if call::<i32>(bus, node, TEXT, "GetNSelections", &()).await? != 1 {
        return None;
    }
    bounds(call(bus, node, TEXT, "GetSelection", &(0_i32,)).await?)
}

async fn selected(session: Connection) -> Option<String> {
    let bus = accessibility_bus(session).await?;
    let window = active_window(&bus).await?;
    let node = focus(&bus, &window).await?;
    if call::<u32>(&bus, &node, ACCESSIBLE, "GetRole", &()).await? == PASSWORD_TEXT {
        return None;
    }
    let selection = range(&bus, &node).await?;
    let text = call(&bus, &node, TEXT, "GetText", &selection).await?;
    if range(&bus, &node).await? != selection
        || !has_state(&bus, &node, FOCUSED).await
        || !has_state(&bus, &window, ACTIVE).await
    {
        return None;
    }
    Some(text)
}

#[cfg(test)]
#[path = "atspi_bus_tests.rs"]
mod bus_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_carets_and_whole_document_sentinel_offsets() {
        for offsets in [(0, -1), (-1, 0), (3, 3), (9, 2), (0, i32::MAX)] {
            assert_eq!(bounds(offsets), None);
        }
        assert_eq!(bounds((7, 12)), Some((7, 12)));
    }
}
