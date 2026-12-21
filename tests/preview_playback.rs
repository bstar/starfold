//! Opt-in Linux playback check with real decoders, a private ALSA sink and no desktop.
//! Build all release helpers first. Run under nix develop with ffmpeg and mkfifo:
//! cargo test --test preview_playback -- --ignored --nocapture
#![cfg(all(target_os = "linux", feature = "terminal-graphics"))]

use serde_json::json;
use starcore::terminal_graphics::{
    media::{Frontend, ToHost},
    protocol::{ClientMessage, Component, ServerMessage},
};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    process::{Child, Command},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

#[test]
#[ignore = "requires release helpers, ffmpeg with x264/x265, and ALSA file plugin"]
fn playback() {
    if let Some(root) = std::env::var_os("FOLD_TEST_SINK_ROOT") {
        exercise(Path::new(&root));
        return;
    }
    let binary = Path::new(env!("CARGO_BIN_EXE_starfold"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("release/starfold");
    assert!(binary.is_file(), "build the release workspace first");
    for codec in ["libx264", "libx265"] {
        for ext in ["mp4", "mkv"] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            fs::create_dir(root.join("files")).unwrap();
            let movie = root.join(format!("files/{codec}.{ext}"));
            let mut ffmpeg = Command::new("ffmpeg");
            ffmpeg.args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=384x216:rate=24:duration=14",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=523:sample_rate=48000:duration=14",
                "-c:v",
                codec,
                "-threads",
                "2",
                "-preset",
                "ultrafast",
                "-c:a",
                "aac",
            ]);
            if codec == "libx265" {
                ffmpeg.args(["-x265-params", "pools=1:log-level=error"]);
            }
            assert!(ffmpeg.arg(&movie).status().unwrap().success());
            assert!(Command::new("mkfifo")
                .arg(root.join("pcm"))
                .status()
                .unwrap()
                .success());
            fs::write(root.join("alsa"),format!("pcm.silent {{ type null }}\npcm.!default {{ type file slave.pcm \"silent\" file \"{}/pcm\" format \"raw\" }}\n",root.display())).unwrap();
            // Set audio routing before CPAL initializes, in a fresh process for every fixture.
            eprintln!("Testing {codec}.{ext}");
            assert!(Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "playback", "--ignored", "--nocapture"])
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap())
                .env("HOME", root)
                .env("XDG_RUNTIME_DIR", root)
                .env("FOLD_TEST_SINK_ROOT", root)
                .env("ALSA_CONFIG_PATH", root.join("alsa"))
                .env("STARFOLD_DIR", root.join("fold"))
                .env("STARFOLD_CONFIG_DIR", root.join("settings"))
                .env("STARFOLD_MOVIE_LOOKUP", "off")
                .env("STARFOLD_UPDATE_CHECK", "off")
                .env("FOLD_TEST_BINARY", &binary)
                .current_dir(root)
                .status()
                .unwrap()
                .success());
        }
    }
}

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn exercise(root: &Path) {
    let audio = Arc::new(AtomicUsize::new(0));
    let counter = audio.clone();
    let fifo = root.join("pcm");
    thread::spawn(move || loop {
        let mut stream = File::open(&fifo).unwrap();
        let mut buf = [0; 4096];
        while let Ok(n @ 1..) = stream.read(&mut buf) {
            if buf[..n].iter().any(|&b| b != 0) {
                counter.fetch_add(n, Ordering::Relaxed);
            }
            thread::sleep(Duration::from_secs_f64(n as f64 / 192000.));
        }
    });
    fs::create_dir(root.join("settings")).unwrap();
    fs::write(root.join("settings/config.toml"),"[ui]\ntheme=\"playtronics\"\ngraphical_palette=\"theme\"\n[open]\ncommand=\"/bin/false\"\n").unwrap();
    let _server = Server(
        Command::new(std::env::var_os("FOLD_TEST_BINARY").unwrap())
            .args(["--graphical-server", "probe", "--directory"])
            .arg(root.join("files"))
            .spawn()
            .unwrap(),
    );
    let path = root.join("fold/graphical/probe.sock");
    let start = Instant::now();
    while !path.exists() {
        assert!(start.elapsed().as_secs() < 5);
        thread::sleep(Duration::from_millis(20));
    }
    let mut socket = UnixStream::connect(path).unwrap();
    socket
        .set_write_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let reader = BufReader::new(socket.try_clone().unwrap());
    let (tx, rx) = crossbeam_channel::bounded(32);
    thread::spawn(move || {
        for line in reader.lines() {
            let Ok(line) = line else { break };
            if tx
                .send(serde_json::from_str::<ServerMessage>(&line).unwrap())
                .is_err()
            {
                break;
            }
        }
    });
    writeln!(socket,"{}",json!({"type":"hello","version":1,"client":"media-check",
        "viewport":{"columns":142,"rows":106,"width":1425,"height":2124,"generation":1},
        "capabilities":{"cell_presentation":false,"pointer_precision":"cells","pixel_geometry":"measured",
          "native_surfaces":true,"pixel_layout":true,"presentation_ack":true,"keyboard":true,"paste":true,"pixel_mouse":true,
          "physical_text":true,"native_paths":true,"native_skins":true,"native_gradients":true,"list_page_v1":true,
          "video":true,"video_player":true,"local_media":true,"image_transport":"none"}})).unwrap();
    let mut frontend = Frontend::new(true);
    let (out, events) = crossbeam_channel::unbounded();
    let mut revision = 0;
    let mut layer = String::new();
    let mut height = 0;
    let mut position = 0.;
    let mut normal = 0;
    let mut before_seek = 0.;
    for (i, (key, ms)) in [
        ("", 1000),
        ("enter", 2000),
        ("char: ", 1100),
        ("char: ", 1100),
        ("right", 1300),
        ("char:e", 1100),
        ("escape", 900),
    ]
    .into_iter()
    .enumerate()
    {
        if i > 0 {
            writeln!(
                socket,
                "{}",
                json!({"type":"input","id":i,"revision":revision,"generation":1,
                "input":{"kind":"key","code":key,"modifiers":0}})
            )
            .unwrap();
        }
        let begin = Instant::now();
        let mut frames = HashSet::new();
        while begin.elapsed() < Duration::from_millis(ms) {
            for msg in rx.try_iter() {
                match msg {
                    ServerMessage::Scene { scene } => {
                        revision = scene.revision;
                        writeln!(
                            socket,
                            "{}",
                            json!({"type":"presented","revision":revision,"generation":1})
                        )
                        .unwrap();
                        layer.clear();
                        for c in scene.components.iter() {
                            if let Component::Image { id, rect, .. } = c {
                                layer.clone_from(id);
                                height = rect.height;
                            }
                        }
                    }
                    ServerMessage::Media { message } => frontend.receive(message, &out).unwrap(),
                    _ => {}
                }
            }
            if let Some((id, img)) = frontend.tick(&out) {
                if layer == id && begin.elapsed() > Duration::from_millis(350) {
                    frames.insert(img.as_raw().iter().step_by(79).copied().collect::<Vec<_>>());
                }
            }
            for msg in events.try_iter() {
                if let ClientMessage::Media {
                    message: ToHost::Status { position: p, .. },
                } = &msg
                {
                    position = *p
                }
                writeln!(socket, "{}", serde_json::to_string(&msg).unwrap()).unwrap();
            }
            thread::sleep(Duration::from_millis(5));
        }
        eprintln!(
            "{key:?} frames={} position={position} height={height}",
            frames.len()
        );
        match i {
            0 => assert!(revision > 0),
            2 => assert!(frames.is_empty(), "paused movie advanced"),
            _ => assert!(
                frames.len() >= 4,
                "no moving video in the scene's image layer"
            ),
        }
        match i {
            1 => normal = height,
            3 => before_seek = position,
            4 => assert!(position > before_seek + 3.),
            5 => assert!(height > normal),
            6 => assert_eq!(height, normal),
            _ => {}
        }
    }
    assert!(audio.load(Ordering::Relaxed) > 4096, "no nonzero PCM");
}
