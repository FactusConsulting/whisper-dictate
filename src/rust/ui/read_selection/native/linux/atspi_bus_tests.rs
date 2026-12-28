//! Serve an editor and the accessibility registry on a per-test session bus.
//! Neither the client nor the server inherits the desktop's bus address.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::Instant;

use zbus::block_on;
use zbus::object_server::InterfaceRef;

use super::*;

struct Launcher(String);

#[zbus::interface(name = "org.a11y.Bus")]
impl Launcher {
    fn get_address(&self) -> &str {
        &self.0
    }
}

struct Accessible {
    state: Vec<u32>,
    role: u32,
    children: Vec<Object>,
}

#[zbus::interface(name = "org.a11y.atspi.Accessible")]
impl Accessible {
    fn get_children(&self) -> &[Object] {
        &self.children
    }

    fn get_state(&self) -> &[u32] {
        &self.state
    }

    fn get_role(&self) -> u32 {
        self.role
    }
}

struct Text {
    selections: Vec<(i32, i32)>,
    shorten_on_read: bool,
    reads: usize,
}

#[zbus::interface(name = "org.a11y.atspi.Text")]
impl Text {
    fn get_n_selections(&self) -> i32 {
        self.selections.len() as i32
    }

    fn get_selection(&self, index: i32) -> zbus::fdo::Result<(i32, i32)> {
        self.selections
            .get(index as usize)
            .copied()
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs("No such selection".into()))
    }

    fn get_text(&mut self, start: i32, end: i32) -> String {
        self.reads += 1;
        if self.shorten_on_read {
            self.selections[0].1 = end - 1;
        }
        "α: Læs 山!"
            .chars()
            .skip(start as usize)
            .take((end - start) as usize)
            .collect()
    }
}

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Desktop {
    server: Connection,
    address: String,
    _daemon: Daemon,
    _directory: tempfile::TempDir,
}

impl Desktop {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let mut daemon = Daemon(
            Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address=1"])
                .arg(format!(
                    "--address=unix:path={}/bus",
                    directory.path().display()
                ))
                .stdout(Stdio::piped())
                .spawn()
                .expect("start private dbus-daemon"),
        );
        let address = BufReader::new(daemon.0.stdout.take().unwrap())
            .lines()
            .next()
            .expect("private bus address")
            .unwrap();
        // zbus keeps serving this connection from a helper thread after
        // `block_on` returns.
        let server = block_on(
            zbus::connection::Builder::address(address.as_str())
                .name("org.a11y.Bus")
                .name("org.a11y.atspi.Registry")
                .name("org.example.Editor")
                .serve_at("/org/a11y/bus", Launcher(address.clone()))
                .build(),
        )
        .unwrap();
        let desktop = Self {
            server,
            address,
            _daemon: daemon,
            _directory: directory,
        };
        // A vanished application must not hide a live, nested text control.
        desktop.node("/org/a11y/atspi/accessible/root", 0, &["/gone", "/app"]);
        desktop.node("/app", 0, &["/background", "/window"]);
        desktop.node("/background", 0, &[]);
        desktop.node("/window", 1 << 1, &["/panel"]);
        desktop.node("/panel", 0, &["/entry"]);
        desktop.node("/entry", 1 << 12, &[]);
        desktop
    }

    fn node(&self, path: &str, state: u32, children: &[&str]) {
        let children = children
            .iter()
            .map(|&child| {
                (
                    "org.example.Editor".to_owned(),
                    OwnedObjectPath::try_from(child).unwrap(),
                )
            })
            .collect();
        let node = Accessible {
            state: vec![state, 0],
            role: 61,
            children,
        };
        block_on(self.server.object_server().at(path, node)).unwrap();
    }

    fn accessible(&self, path: &str) -> InterfaceRef<Accessible> {
        block_on(self.server.object_server().interface(path)).unwrap()
    }

    fn expose_text(&self) -> InterfaceRef<Text> {
        let text = Text {
            selections: vec![(3, 8)],
            shorten_on_read: false,
            reads: 0,
        };
        block_on(self.server.object_server().at("/entry", text)).unwrap();
        block_on(self.server.object_server().interface("/entry")).unwrap()
    }

    fn read_at(&self, at: Instant) -> Result<String> {
        let session = zbus::connection::Builder::address(self.address.as_str());
        selection_from(&Press { at }, session.build())
    }

    fn read(&self) -> Result<String> {
        self.read_at(Instant::now())
    }
}

#[test]
fn reads_only_the_selected_unicode_characters_in_the_active_window() {
    let desktop = Desktop::new();
    let text = desktop.expose_text();
    assert_eq!(desktop.read().as_deref(), Ok("Læs 山"));
    assert_eq!(block_on(text.get()).reads, 1);
}

#[test]
fn expired_shortcut_cannot_read_the_current_selection() {
    let desktop = Desktop::new();
    let text = desktop.expose_text();
    assert_eq!(
        desktop.read_at(Instant::now() - Duration::from_secs(3)),
        Err(STALE)
    );
    assert_eq!(block_on(text.get()).reads, 0);
}

#[test]
fn refuses_non_text_controls_and_never_fetches_password_contents() {
    let desktop = Desktop::new();
    let entry = desktop.accessible("/entry");
    block_on(entry.get_mut()).role = 43; // Push button, no Text interface.
    assert_eq!(desktop.read(), Err(NO_SELECTION));

    block_on(entry.get_mut()).role = 40; // Password fields may still expose Text.
    let text = desktop.expose_text();
    assert_eq!(desktop.read(), Err(NO_SELECTION));
    assert_eq!(block_on(text.get()).reads, 0);
}

#[test]
fn ambiguous_window_or_missing_focus_state_cannot_disclose_text() {
    let desktop = Desktop::new();
    let text = desktop.expose_text();
    let background = desktop.accessible("/background");
    block_on(background.get_mut()).state[0] = 1 << 1;
    assert_eq!(desktop.read(), Err(NO_SELECTION));
    block_on(background.get_mut()).state[0] = 0;

    let entry = desktop.accessible("/entry");
    for state in [vec![], vec![0, 1 << 12]] {
        block_on(entry.get_mut()).state = state;
        assert_eq!(desktop.read(), Err(NO_SELECTION));
    }
    assert_eq!(block_on(text.get()).reads, 0);
}

#[test]
fn missing_multiple_and_invalid_ranges_are_rejected_before_fetching_text() {
    let desktop = Desktop::new();
    let text = desktop.expose_text();
    for selections in [vec![], vec![(0, 1), (3, 8)], vec![(0, -1)], vec![(8, 3)]] {
        block_on(text.get_mut()).selections = selections;
        assert_eq!(desktop.read(), Err(NO_SELECTION));
    }
    assert_eq!(block_on(text.get()).reads, 0);
}

#[test]
fn discards_text_if_the_selection_changes_during_the_read() {
    let desktop = Desktop::new();
    let text = desktop.expose_text();
    block_on(text.get_mut()).shorten_on_read = true;
    assert_eq!(desktop.read(), Err(NO_SELECTION));
    assert_eq!(block_on(text.get()).reads, 1);
}
