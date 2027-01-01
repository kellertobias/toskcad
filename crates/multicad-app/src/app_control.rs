//! MCP control of the open desktop window. Tool jobs are queued for the UI
//! thread, which runs them against the project bound to each connection.
use multicad_mcp::{Host, Job, Scope};
use multicad_model::GeometryBackend;
use multicad_ui::{
    application::external_control::{
        ControlClient, ControlRequest, ControlStatus, ExternalControl,
    },
    egui,
};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
};

// This opt-in belongs to the local desktop host. Portable settings and
// projects must never be able to enable a listener on another machine.
#[cfg(unix)]
struct Startup {
    path: PathBuf,
    enabled: bool,
}
#[cfg(unix)]
impl Startup {
    const OPT_IN: &[u8] = b"enabled\n";

    fn load(directory: PathBuf) -> std::io::Result<Self> {
        let path = directory.join("mcp-startup");
        let enabled = match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(e),
            Ok(meta) if meta.is_file() && meta.len() == Self::OPT_IN.len() as u64 => {
                std::fs::read(&path)? == Self::OPT_IN
            }
            Ok(_) => false,
        };
        Ok(Self { path, enabled })
    }

    fn save(&mut self, enabled: bool) -> std::io::Result<()> {
        use std::io::Write;
        if enabled {
            let directory = self.path.parent().expect("startup file has a parent");
            std::fs::create_dir_all(directory)?;
            let mut file = tempfile::NamedTempFile::new_in(directory)?;
            file.write_all(Self::OPT_IN)?;
            file.persist(&self.path)?;
        } else if let Err(e) = std::fs::remove_file(&self.path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            return Err(e);
        }
        self.enabled = enabled;
        Ok(())
    }
}

struct WindowHost {
    output_directory: Option<PathBuf>,
    geometry_backend: GeometryBackend,
    pair_cycle_proofs: Option<multicad_model::PairCycleProofStore>,
    connection: u64,
    jobs: Mutex<Sender<ControlRequest>>,
    wake: egui::Context,
}
impl Host for WindowHost {
    fn png_renderer(&self) -> Option<multicad_mcp::host::PngRenderer> {
        Some(crate::mcp::render_png)
    }
    fn drawing_render_directory(&self) -> Option<PathBuf> {
        self.output_directory.clone()
    }
    fn model_import_directory(&self) -> Option<PathBuf> {
        self.output_directory
            .as_ref()
            .map(|dir| dir.with_file_name("MCP Imports"))
    }
    fn geometry_backend(&self) -> GeometryBackend {
        self.geometry_backend
    }
    fn pair_cycle_proofs(&self) -> Option<multicad_model::PairCycleProofStore> {
        self.pair_cycle_proofs.clone()
    }
    fn scope(&self) -> Scope {
        Scope {
            mode: "application",
            transport: "local-socket",
            project: None,
            export_directory: None,
            read_only: false,
        }
    }
    fn submit(&self, job: Job) -> Result<(), String> {
        self.jobs
            .lock()
            .map_err(|_| "The window control queue failed")?
            .send(ControlRequest {
                connection: self.connection,
                job,
            })
            .map_err(|_| "The ToskCAD window closed")?;
        self.wake.request_repaint();
        Ok(())
    }
}

/// The per-user socket a window listens on and `--mcp --app` connects to.
pub fn default_endpoint() -> Result<PathBuf, String> {
    #[cfg(unix)]
    return multicad_mcp::local_socket::default_endpoint();
    #[cfg(not(unix))]
    Err("Window control is available on macOS and Linux".into())
}

pub struct WindowControl {
    geometry_backend: GeometryBackend,
    pair_cycle_proofs: Option<multicad_model::PairCycleProofStore>,
    endpoint: Result<PathBuf, String>,
    wake: egui::Context,
    sender: Sender<ControlRequest>,
    receiver: Receiver<ControlRequest>,
    clients: Arc<Mutex<BTreeMap<u64, String>>>,
    #[cfg(unix)]
    listener: Option<multicad_mcp::local_socket::Listener>,
    #[cfg(unix)]
    startup: Option<Startup>,
    error: Option<String>,
}
impl WindowControl {
    pub fn desktop(wake: egui::Context, backend: GeometryBackend) -> Self {
        let control = Self::new(wake, default_endpoint(), backend);
        #[cfg(unix)]
        if let Some(directory) =
            crate::files::ProjectStore::user_directory().filter(|p| p.is_absolute())
        {
            return control.with_startup(directory);
        }
        control
    }

    #[cfg(unix)]
    fn with_startup(mut self, directory: PathBuf) -> Self {
        match Startup::load(directory) {
            Ok(startup) => {
                let enabled = startup.enabled;
                self.startup = Some(startup);
                if enabled {
                    // set_enabled retains any bind error for the connection panel.
                    // Another window may already be serving this user.
                    let _ = self.set_enabled(true);
                }
            }
            Err(error) => self.error = Some(format!("Cannot load MCP startup setting: {error}")),
        }
        self
    }

    fn output_directory(&self) -> Option<PathBuf> {
        #[cfg(unix)]
        return self
            .startup
            .as_ref()?
            .path
            .parent()
            .map(|dir| dir.join("MCP Exports"));
        #[cfg(not(unix))]
        None
    }
    fn new(
        wake: egui::Context,
        endpoint: Result<PathBuf, String>,
        geometry_backend: GeometryBackend,
    ) -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            geometry_backend,
            pair_cycle_proofs: multicad_model::current_pair_cycle_proofs(),
            endpoint,
            wake,
            sender,
            receiver,
            clients: Arc::default(),
            #[cfg(unix)]
            listener: None,
            #[cfg(unix)]
            startup: None,
            error: None,
        }
    }
    #[cfg(unix)]
    fn start(&mut self) -> Result<(), String> {
        let path = self.endpoint.clone()?;
        let sender = self.sender.clone();
        let wake = self.wake.clone();
        let clients = Arc::clone(&self.clients);
        let pair_cycle_proofs = self.pair_cycle_proofs.clone();
        let geometry_backend = self.geometry_backend;
        let events_wake = self.wake.clone();
        let output_directory = self.output_directory();
        self.listener = Some(multicad_mcp::local_socket::Listener::bind(
            path,
            move |connection| {
                Arc::new(WindowHost {
                    output_directory: output_directory.clone(),
                    geometry_backend,
                    pair_cycle_proofs: pair_cycle_proofs.clone(),
                    connection,
                    jobs: Mutex::new(sender.clone()),
                    wake: wake.clone(),
                })
            },
            move |event| {
                let mut clients = clients.lock().unwrap_or_else(|e| e.into_inner());
                match event {
                    multicad_mcp::local_socket::Event::Connected { connection, client } => {
                        clients.insert(connection, client);
                    }
                    multicad_mcp::local_socket::Event::Disconnected { connection } => {
                        clients.remove(&connection);
                    }
                }
                events_wake.request_repaint();
            },
        )?);
        Ok(())
    }
    #[cfg(not(unix))]
    fn start(&mut self) -> Result<(), String> {
        Err("Window control is available on macOS and Linux. On this platform, use toskcad --mcp for a headless document.".into())
    }
    fn enabled(&self) -> bool {
        #[cfg(unix)]
        return self.listener.is_some();
        #[cfg(not(unix))]
        false
    }
}
impl ExternalControl for WindowControl {
    fn set_enabled(&mut self, enabled: bool) -> Result<(), String> {
        self.error = None;
        if enabled {
            if self.enabled() {
                return Ok(());
            }
            self.start().inspect_err(|e| self.error = Some(e.clone()))
        } else {
            #[cfg(unix)]
            {
                self.listener = None;
            }
            // Calls queued before the switch never reach the document.
            while let Ok(request) = self.receiver.try_recv() {
                (request.job)(Err("MCP connections were turned off".into()));
            }
            self.clients
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            Ok(())
        }
    }
    #[cfg(unix)]
    fn set_start_on_launch(&mut self, enabled: bool) -> Result<(), String> {
        self.startup
            .as_mut()
            .ok_or("MCP startup preferences are unavailable in this host")?
            .save(enabled)
            .map_err(|error| format!("Cannot save MCP startup setting: {error}"))
    }
    fn status(&self) -> ControlStatus {
        ControlStatus {
            enabled: self.enabled(),
            #[cfg(unix)]
            start_on_launch: self.startup.as_ref().map(|pref| pref.enabled),
            #[cfg(not(unix))]
            start_on_launch: None,
            drawing_render_directory: self.output_directory(),
            model_import_directory: self
                .output_directory()
                .map(|dir| dir.with_file_name("MCP Imports")),
            endpoint: self.endpoint.as_ref().ok().map(|p| p.display().to_string()),
            clients: self
                .clients
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .map(|(connection, name)| ControlClient {
                    connection: *connection,
                    name: name.clone(),
                })
                .collect(),
            error: self
                .error
                .clone()
                .or_else(|| self.endpoint.as_ref().err().cloned()),
        }
    }
    fn poll(&mut self) -> Option<ControlRequest> {
        self.receiver.try_recv().ok()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use multicad_mcp::{
        Headless, Workspace,
        tools::{Call, dispatch},
    };
    use multicad_ui::application::Application;
    use serde_json::{Value, json};
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixStream,
        sync::atomic::AtomicBool,
    };

    /// One parameter-driven part with a cut, then Undo and Redo. Returns the
    /// observable results; entity IDs differ between runs by design.
    fn workflow(call: &mut dyn FnMut(&str, Value) -> Value) -> Value {
        let mm = |v: f64| json!({ "value": v, "unit": "mm" });
        call(
            "set_parameter",
            json!({ "expected_revision": 0, "name": "width", "expression": "40", "unit": "mm" }),
        );
        call(
            "set_parameter",
            json!({ "expected_revision": 1, "name": "depth", "expression": "=$width/2", "unit": "mm" }),
        );
        let sketch = call(
            "create_sketch",
            json!({ "expected_revision": 2, "plane": "xz", "name": "Base" }),
        )["sketch"]
            .clone();
        call(
            "sketch_add_rectangle",
            json!({ "expected_revision": 3, "sketch": sketch, "origin_mm": [0, 0],
                    "width": { "expression": "=$width", "unit": "mm" },
                    "height": { "expression": "=$depth", "unit": "mm" } }),
        );
        let part = call(
            "extrude",
            json!({ "expected_revision": 4, "sketch": sketch, "regions": [0],
                    "distance": mm(5.), "operation": "new_body" }),
        )["created"][0]["part"]
            .clone();
        let hole = call(
            "create_sketch",
            json!({ "expected_revision": 5, "plane": "xz", "name": "Hole" }),
        )["sketch"]
            .clone();
        call(
            "sketch_add_circle",
            json!({ "expected_revision": 6, "sketch": hole, "center_mm": [10, 10], "diameter": mm(4.) }),
        );
        call(
            "extrude",
            json!({ "expected_revision": 7, "sketch": hole, "regions": [0], "distance": mm(5.),
                    "operation": "cut", "target_part": part, "reverse": true }),
        );
        call(
            "set_parameter",
            json!({ "expected_revision": 8, "name": "width", "expression": "60", "unit": "mm" }),
        );
        let edited = call("evaluate_model", json!({}));
        call("undo", json!({ "expected_revision": 9 }));
        let undone = call("evaluate_model", json!({}));
        call("redo", json!({ "expected_revision": 10 }));
        let info = call("document_info", json!({}));
        let parameters = call("list_parameters", json!({}));
        let strip = |model: &Value| {
            model["parts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| json!({ "volume": p["volume_mm3"], "bounds": p["bounds_mm"], "solids": p["solid_count"] }))
                .collect::<Vec<_>>()
        };
        // Entity IDs are random, so list order is not part of equivalence.
        let mut rows: Vec<Value> = parameters["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| json!([p["name"], p["expression"], p["value"], p["role"]]))
            .collect();
        rows.sort_by_key(|r| r.to_string());
        json!({
            "edited": strip(&edited),
            "undone": strip(&undone),
            "revision": info["revision"],
            "counts": info["entity_counts"],
            "parameters": rows,
        })
    }

    struct Wire {
        reader: BufReader<UnixStream>,
        writer: UnixStream,
        next: u64,
    }
    impl Wire {
        fn request(&mut self, method: &str, params: Value) -> Value {
            let id = self.next;
            self.next += 1;
            let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
            writeln!(self.writer, "{message}").unwrap();
            loop {
                let mut line = String::new();
                assert!(
                    self.reader.read_line(&mut line).unwrap() > 0,
                    "window closed"
                );
                let reply: Value = serde_json::from_str(&line).unwrap();
                if reply["id"] == json!(id) {
                    return reply;
                }
            }
        }
        fn call(&mut self, name: &str, arguments: Value) -> Value {
            let reply = self.request(
                "tools/call",
                json!({ "name": name, "arguments": arguments }),
            );
            reply["result"]["structuredContent"].clone()
        }
    }
    fn connect(path: &std::path::Path) -> Wire {
        let stream = UnixStream::connect(path).unwrap();
        let mut wire = Wire {
            reader: BufReader::new(stream.try_clone().unwrap()),
            writer: stream,
            next: 1,
        };
        wire.request(
            "initialize",
            json!({ "protocolVersion": "2025-06-18", "capabilities": {},
                    "clientInfo": { "name": "window-test", "version": "1" } }),
        );
        writeln!(
            wire.writer,
            "{}",
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
        )
        .unwrap();
        wire
    }

    /// Pump the window's UI-thread queue until `client` finishes.
    fn pump<T: Send + 'static>(
        app: &mut Application,
        client: impl FnOnce() -> T + Send + 'static,
    ) -> T {
        let worker = std::thread::spawn(client);
        while !worker.is_finished() {
            app.run_external_jobs();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        worker.join().unwrap()
    }

    #[test]
    fn startup_is_opt_in_and_independent_of_the_current_session() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("private/app.sock");
        let profile = directory.path().join("profile");
        let launch = || {
            WindowControl::new(
                egui::Context::default(),
                Ok(socket.clone()),
                GeometryBackend::Rust,
            )
            .with_startup(profile.clone())
        };
        let mut first = launch();
        assert_eq!(first.status().start_on_launch, Some(false));
        assert!(!first.enabled());
        first.set_enabled(true).unwrap();
        drop(first);
        let mut second = launch();
        assert!(
            !second.enabled(),
            "a session switch does not grant future access"
        );
        second.set_start_on_launch(true).unwrap();
        assert!(!second.enabled());
        drop(second);

        let mut third = launch();
        assert!(third.enabled());
        assert_eq!(third.status().start_on_launch, Some(true));
        let busy = launch();
        assert!(!busy.enabled());
        assert!(busy.status().error.unwrap().contains("already accepts"));
        assert_eq!(busy.status().start_on_launch, Some(true));
        drop(busy);
        third.set_enabled(false).unwrap();
        assert!(!socket.exists());
        drop(third);

        let mut fourth = launch();
        assert!(fourth.enabled());
        fourth.set_start_on_launch(false).unwrap();
        assert!(fourth.enabled());
        let mut app = Application::new(Box::new(crate::files::SnapshotStore)).unwrap();
        app.set_external_control(Box::new(fourth));
        let path = socket.clone();
        let info = pump(&mut app, move || {
            connect(&path).call("document_info", json!({}))
        });
        assert_eq!(info["scope"]["mode"], "application");
        drop(app);
        assert!(!launch().enabled());
    }

    #[test]
    fn invalid_startup_data_and_a_blocked_endpoint_fail_closed() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("private/app.sock");
        let profile = directory.path().to_path_buf();
        let marker = profile.join("mcp-startup");
        let launch = || {
            WindowControl::new(
                egui::Context::default(),
                Ok(socket.clone()),
                GeometryBackend::Rust,
            )
            .with_startup(profile.clone())
        };
        std::fs::write(&marker, b"invalid\n").unwrap();
        assert!(!launch().enabled());
        std::fs::remove_file(&marker).unwrap();
        let other = profile.join("other");
        std::fs::write(&other, Startup::OPT_IN).unwrap();
        std::os::unix::fs::symlink(&other, &marker).unwrap();
        assert!(!launch().enabled());
        std::fs::remove_file(&marker).unwrap();
        std::fs::create_dir(&marker).unwrap();
        let mut blocked = launch();
        assert!(blocked.set_start_on_launch(true).is_err());
        assert_eq!(blocked.status().start_on_launch, Some(false));
        std::fs::remove_dir(&marker).unwrap();
        blocked.set_start_on_launch(true).unwrap();
        blocked.set_enabled(true).unwrap();
        drop(blocked);
        std::fs::write(&socket, b"keep").unwrap();
        let failed = launch();
        assert!(!failed.enabled());
        assert!(failed.status().error.unwrap().contains("Not a socket"));
        assert_eq!(std::fs::read(&socket).unwrap(), b"keep");
        std::fs::remove_file(&socket).unwrap();
        drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
        assert!(launch().enabled(), "a stale socket is recoverable");
    }

    #[test]
    fn a_local_socket_follows_the_open_windows_geometry_backend() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("private").join("app.sock");
        let mut control = WindowControl::new(
            egui::Context::default(),
            Ok(socket.clone()),
            GeometryBackend::Rust,
        );
        control.set_enabled(true).unwrap();
        let mut app = Application::new(Box::new(crate::files::SnapshotStore)).unwrap();
        app.set_external_control(Box::new(control));
        let info = pump(&mut app, move || {
            connect(&socket).call("document_info", json!({}))
        });
        assert_eq!(info["geometry_backend"], "rust");
        assert_eq!(info["scope"]["mode"], "application");
        assert!(info["scope"]["export_directory"].is_null());
    }

    #[test]
    fn desktop_model_inbox_imports_populated_board_into_the_active_view() {
        use multicad_kernel::rust_kernel::{Rational, step::write_box};
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("private/app.sock");
        let mut control = WindowControl::new(
            egui::Context::default(),
            Ok(socket.clone()),
            GeometryBackend::Rust,
        )
        .with_startup(directory.path().to_path_buf());
        control.set_enabled(true).unwrap();
        let inbox = directory.path().join("MCP Imports");
        std::fs::create_dir(&inbox).unwrap();
        let source = r#"(kicad_pcb (version 20240108)(general (thickness 1.6))
(gr_rect(start 0 0)(end 80 50)(layer "Edge.Cuts"))
(footprint "Housing" (layer "F.Cu")(at 20 20)(property "Reference" "U1")
(model "${KICAD9_3DMODEL_DIR}/housing.step" (offset(xyz 0 0 10))(rotate(xyz 90 0 0))))
(footprint "Header" (layer "B.Cu")(at 60 14)(property "Reference" "J1")
(fp_rect(start -3 -2)(end 3 2)(layer "B.CrtYd"))
(pad "1" thru_hole circle (at 0 0)(size 2 2)(drill 1))))"#;
        std::fs::write(inbox.join("board.kicad_pcb"), source).unwrap();
        let step = write_box(
            [20, 10, 4].map(|v| Rational::new(v, 1).unwrap()),
            [0.; 3],
            [0., 0., 1.],
            [1., 0., 0.],
        )
        .unwrap();
        std::fs::write(inbox.join("housing.step"), step).unwrap();
        std::os::unix::fs::symlink(inbox.join("board.kicad_pcb"), inbox.join("alias.kicad_pcb"))
            .unwrap();
        let mut app = Application::new(Box::new(crate::files::SnapshotStore)).unwrap();
        app.set_external_control(Box::new(control));
        app.set_client_trusted("window-test", true);
        pump(&mut app, move || {
            let mut wire = connect(&socket);
            let info = wire.call("document_info", json!({}));
            assert_eq!(info["scope"]["model_import_directory"], json!(inbox));
            assert!(info["scope"]["export_directory"].is_null());
            let mut import = |name: &str| {
                wire.call(
                    "import_kicad",
                    json!({"expected_revision":0,"file_name":name,"min_hole_mm":0}),
                )
            };
            for name in ["../board.kicad_pcb", "alias.kicad_pcb"] {
                assert_eq!(import(name)["code"], "out_of_scope");
            }
            let board = import("board.kicad_pcb");
            assert_eq!(board["revision"], 1, "{board}");
            assert!(board["board_part"].is_string());
            assert_eq!(board["holes"], 1);
            assert_eq!(board["components"].as_array().unwrap().len(), 2);
            assert_eq!(board["drawing_parts"].as_array().unwrap().len(), 3);
            assert_eq!(board["envelopes"], json!(["J1"]));
        });
        assert_eq!(app.mode(), multicad_ui::registry::Mode::Model);
    }

    #[test]
    fn desktop_exports_native_drawings_and_renders_in_an_output_only_folder() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("private/app.sock");
        let mut control = WindowControl::new(
            egui::Context::default(),
            Ok(socket.clone()),
            GeometryBackend::Rust,
        )
        .with_startup(directory.path().to_path_buf());
        control.set_enabled(true).unwrap();
        let output = directory.path().join("MCP Exports");
        assert_eq!(
            control.status().drawing_render_directory.as_ref(),
            Some(&output)
        );
        let mut app = Application::new(Box::new(crate::files::SnapshotStore)).unwrap();
        app.set_external_control(Box::new(control));
        app.set_client_trusted("window-test", true);

        pump(&mut app, move || {
            let mut wire = connect(&socket);
            let info = wire.call("document_info", json!({}));
            assert_eq!(info["scope"]["drawing_render_directory"], json!(output));
            assert!(info["scope"]["export_directory"].is_null());
            assert!(!output.exists());
            let mut ok = |name, args| {
                let value = wire.call(name, args);
                assert!(value.get("code").is_none(), "{name}: {value}");
                value
            };
            let sketch = ok(
                "create_sketch",
                json!({"expected_revision":0, "plane":"xy", "name":"Base"}),
            )["sketch"]
                .clone();
            ok(
                "sketch_add_rectangle",
                json!({"expected_revision":1,"sketch":sketch,"origin_mm":[0,0],
                "width":{"value":80,"unit":"mm"},"height":{"value":40,"unit":"mm"}}),
            );
            let body = ok(
                "extrude",
                json!({"expected_revision":2,"sketch":sketch,"regions":[0],
                "operation":"new_body","distance":{"value":20,"unit":"mm"}}),
            );
            let drawing = ok(
                "set_drawing",
                json!({"expected_revision":3,"name":"Shop",
                "pages":[{"standard_views":[body["created"][0]["part"]]}]}),
            );
            let scene = ok(
                "set_render_scene",
                json!({"expected_revision":4,"name":"Product",
                "camera_eye_mm":[150,-120,100],"camera_target_mm":[40,20,10]}),
            );
            let png = ok(
                "export_render",
                json!({"expected_revision":5,"scene":scene["scene"],
                "file_name":"part.png","width":320,"height":180}),
            );
            let pdf = ok(
                "export_drawing",
                json!({"expected_revision":5,"book":drawing["book"],"file_name":"shop.pdf"}),
            );
            assert_eq!(pdf["path"], json!(output.join("shop.pdf")));
            assert!(
                std::fs::read(output.join("shop.pdf"))
                    .unwrap()
                    .starts_with(b"%PDF-")
            );
            let image = std::fs::read(output.join("part.png")).unwrap();
            assert_eq!(png["bytes"], image.len());
            assert!(image.starts_with(b"\x89PNG\r\n\x1a\n"));
            assert_eq!(ok("document_info", json!({}))["revision"], 5);
            assert_eq!(
                wire.call(
                    "export_step",
                    json!({"file_name":"outside.step","part":body["created"][0]["part"]})
                )["code"],
                "out_of_scope"
            );
            assert_eq!(output.read_dir().unwrap().count(), 2);
        });
    }

    #[test]
    fn rust_window_and_headless_control_produce_equivalent_documents() {
        window_and_headless_equivalence(GeometryBackend::Rust);
    }

    fn window_and_headless_equivalence(backend: GeometryBackend) {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("private").join("app.sock");
        let mut control = WindowControl::new(egui::Context::default(), Ok(socket.clone()), backend);
        control.set_enabled(true).unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(socket.parent().unwrap()), 0o700);
        assert_eq!(mode(&socket), 0o600);
        let mut app = Application::new(Box::new(crate::files::SnapshotStore)).unwrap();
        app.set_external_control(Box::new(control));
        // Equivalence is about results, so this client applies without review.
        app.set_client_trusted("window-test", true);

        let path = socket.clone();
        let window = pump(&mut app, move || {
            let mut wire = connect(&path);
            let info = wire.call("document_info", json!({}));
            assert_eq!(info["scope"]["mode"], "application");
            assert_eq!(info["scope"]["transport"], "local-socket");
            workflow(&mut |name, arguments| {
                let value = wire.call(name, arguments);
                assert!(value.get("code").is_none(), "{name}: {value}");
                value
            })
        });

        let headless = Headless::with_geometry_backend(
            Workspace::new(multicad_core::document::Document::new("Untitled").unwrap()).unwrap(),
            None,
            false,
            backend,
        );
        let call = Call {
            actor: multicad_core::commands::Actor {
                id: "mcp:window-test".into(),
                channel: multicad_core::commands::Channel::Mcp,
            },
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let reference =
            workflow(&mut |name, arguments| dispatch(&headless, &call, name, arguments).unwrap());
        for key in ["revision", "counts", "parameters"] {
            assert_eq!(window[key], reference[key], "{key}");
        }
        for (state, expected_volume) in [("edited", 9000.), ("undone", 4000.)] {
            for result in [&window, &reference] {
                let parts = result[state].as_array().unwrap();
                assert_eq!(parts.len(), 1, "{state}");
                assert_eq!(parts[0]["solids"], 1, "{state}");
                let volume = parts[0]["volume"].as_f64().unwrap();
                // OCCT integration may differ by a few ULPs between equivalent
                // solids. Both transports must still yield the analytic box
                // volume in mm³, with all document state compared exactly.
                assert!(
                    (volume - expected_volume).abs() <= 1e-8,
                    "{state}: {volume} mm³, expected {expected_volume} mm³"
                );
            }
            assert_eq!(window[state][0]["bounds"], reference[state][0]["bounds"]);
        }
        assert_eq!(window["revision"], 11);

        // The window's own Session holds the result, attributed to MCP.
        let session = &app.current().session;
        assert_eq!(session.revision(), 11);
        let last = session.activity().last().unwrap();
        assert_eq!(last.actor.id, "mcp:window-test");
        assert_eq!(last.actor.channel, multicad_core::commands::Channel::Mcp);
        let canonical = |d: &multicad_core::document::Document| {
            let mut kinds: Vec<_> = d
                .entities()
                .map(|e| (format!("{:?}", e.data.kind()), e.name.clone()))
                .collect();
            kinds.sort();
            kinds
        };
        assert_eq!(
            canonical(session.document()),
            canonical(&headless.document())
        );
    }

    #[test]
    fn rust_reviewed_window_changes_preview_and_apply_only_when_accepted() {
        reviewed_window_changes(GeometryBackend::Rust);
    }

    fn reviewed_window_changes(backend: GeometryBackend) {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("private").join("app.sock");
        let mut control = WindowControl::new(egui::Context::default(), Ok(socket.clone()), backend);
        control.set_enabled(true).unwrap();
        let mut app = Application::new(Box::new(crate::files::SnapshotStore)).unwrap();
        app.set_external_control(Box::new(control));
        app.set_scene_backends(crate::modeling::Backend::factory(backend).unwrap());
        let path = socket.clone();
        let (mut wire, sketch) = pump(&mut app, move || {
            let mut wire = connect(&path);
            // Set up a rectangle while trusted (see below), then review.
            let sketch = wire.call(
                "create_sketch",
                json!({ "expected_revision": 0, "plane": "xy", "name": "Base" }),
            );
            (wire, sketch)
        });
        // The first call was reviewed: nothing changed until it is accepted.
        assert_eq!(sketch["status"], "pending_review");
        assert_eq!(app.current().session.revision(), 0);
        let review = sketch["review"].as_u64().unwrap();
        assert_eq!(app.accept_review(review).unwrap(), 1);
        let sketch = sketch["sketch"].as_str().unwrap().to_owned();
        app.set_client_trusted("window-test", true);
        let mut wire = pump(&mut app, move || {
            wire.call(
                "sketch_add_rectangle",
                json!({ "expected_revision": 1, "sketch": sketch, "origin_mm": [0, 0],
                        "width": { "value": 30, "unit": "mm" }, "height": { "value": 20, "unit": "mm" } }),
            );
            wire
        });
        assert_eq!(
            app.current().session.revision(),
            2,
            "trusted calls apply directly"
        );
        app.set_client_trusted("window-test", false);
        let sketch_id = app
            .current()
            .session
            .document()
            .entities()
            .find(|e| e.name == "Base")
            .unwrap()
            .id
            .to_string();
        let (mut wire, extrude) = pump(&mut app, move || {
            let extrude = wire.call(
                "extrude",
                json!({ "expected_revision": 2, "sketch": sketch_id, "regions": [0],
                        "distance": { "value": 10, "unit": "mm" }, "operation": "new_body" }),
            );
            (wire, extrude)
        });
        assert_eq!(extrude["status"], "pending_review", "{extrude}");
        let review = extrude["review"].as_u64().unwrap();
        assert_eq!(app.current().session.revision(), 2);

        // Preview the candidate through the selected backend without committing.
        app.preview_review(review).unwrap();
        for _ in 0..2000 {
            app.tick_reviews();
            if app.review_preview_scene().is_some() || app.review_preview_error().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(
            app.review_preview_error().is_none(),
            "{:?}",
            app.review_preview_error()
        );
        let scene = app.review_preview_scene().expect("review preview scene");
        let bounds = scene
            .native_instance_bounds(scene.instances()[0].id)
            .unwrap();
        assert!((bounds[1][0] - bounds[0][0] - 30.).abs() < 1e-6);
        assert!((bounds[1][2] - bounds[0][2] - 10.).abs() < 1e-6);
        assert!(app.current().sketch.review_scene_shown());
        assert_eq!(
            app.current().session.revision(),
            2,
            "a preview never commits"
        );

        assert_eq!(app.accept_review(review).unwrap(), 3);
        app.tick_reviews();
        assert!(
            !app.current().sketch.review_scene_shown(),
            "the preview closes on accept"
        );
        let accepted = app.current().session.activity().last().unwrap().clone();
        assert_eq!(accepted.actor.id, "mcp:window-test");

        // A queued change goes stale when the window edits first.
        let (mut wire, queued) = pump(&mut app, move || {
            let queued = wire.call(
                "set_parameter",
                json!({ "expected_revision": 3, "name": "w", "expression": "1", "unit": "mm" }),
            );
            (wire, queued)
        });
        let stale = queued["review"].as_u64().unwrap();
        app.current_mut()
            .session
            .undo(
                3,
                multicad_core::commands::Actor::local(multicad_core::commands::Channel::Ui),
            )
            .unwrap();
        app.tick_reviews();
        assert!(app.accept_review(stale).is_err());
        let (mut wire, rejected) = pump(&mut app, move || {
            let rejected = wire.call(
                "set_parameter",
                json!({ "expected_revision": 4, "name": "w", "expression": "1", "unit": "mm" }),
            );
            (wire, rejected)
        });
        let rejected = rejected["review"].as_u64().unwrap();
        app.reject_review(rejected).unwrap();
        let (states, activity) = pump(&mut app, move || {
            let states = [stale, rejected].map(|review| {
                wire.call("review_status", json!({ "review": review }))["state"]["state"].clone()
            });
            (states, wire.call("activity", json!({ "limit": 100 })))
        });
        assert_eq!(states, [json!("stale"), json!("rejected")]);
        let outcomes: Vec<_> = activity["entries"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .map(|e| {
                format!(
                    "{}:{}",
                    e["outcome"].as_str().unwrap(),
                    e["actor"]["id"].as_str().unwrap()
                )
            })
            .collect();
        assert_eq!(
            outcomes,
            [
                "previewed:mcp:window-test",
                "applied:mcp:window-test",
                "applied:mcp:window-test",
                "previewed:mcp:window-test",
                "applied:mcp:window-test",
                "previewed:mcp:window-test",
                "undone:local-user",
                "stale:mcp:window-test",
                "previewed:mcp:window-test",
                "rejected:mcp:window-test",
                "inspected:mcp:window-test",
                "inspected:mcp:window-test",
            ],
            "Undo in the window added an entry and removed none"
        );
    }

    #[test]
    fn window_drafts_block_external_edits_and_disabling_rejects_queued_calls() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("private").join("app.sock");
        let mut control = WindowControl::new(
            egui::Context::default(),
            Ok(socket.clone()),
            GeometryBackend::OpenCascade,
        );
        control.set_enabled(true).unwrap();
        assert!(
            WindowControl::new(
                egui::Context::default(),
                Ok(socket.clone()),
                GeometryBackend::OpenCascade
            )
            .set_enabled(true)
            .unwrap_err()
            .contains("already accepts")
        );
        let mut app = Application::new(Box::new(crate::files::SnapshotStore)).unwrap();
        app.set_external_control(Box::new(control));
        let row = app.current_mut().editor.rows.last_mut().unwrap();
        row.name = "draft".into();
        row.expression = "1".into();
        assert!(app.current().editor.dirty());
        let path = socket.clone();
        let (busy, info) = pump(&mut app, move || {
            let mut wire = connect(&path);
            let busy = wire.call(
                "set_parameter",
                json!({ "expected_revision": 0, "name": "w", "expression": "1", "unit": "mm" }),
            );
            (busy, wire.call("document_info", json!({})))
        });
        assert_eq!(busy["code"], "busy");
        assert_eq!(busy["current_revision"], 0);
        assert_eq!(info["revision"], 0, "inspection stays available");
        assert_eq!(app.current().session.revision(), 0);

        // A job still queued when connections are turned off is refused.
        let mut control = WindowControl::new(
            egui::Context::default(),
            Ok(socket.clone()),
            GeometryBackend::OpenCascade,
        );
        control.set_enabled(true).unwrap_err();
        let (sender, receiver) = mpsc::sync_channel(1);
        control
            .sender
            .send(ControlRequest {
                connection: 9,
                job: Box::new(move |owner| {
                    let _ = sender.send(owner.err());
                }),
            })
            .unwrap();
        control.set_enabled(false).unwrap();
        assert!(control.poll().is_none());
        assert_eq!(
            receiver.recv().unwrap().as_deref(),
            Some("MCP connections were turned off")
        );
    }
}
