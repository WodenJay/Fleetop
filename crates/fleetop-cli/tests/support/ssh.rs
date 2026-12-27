#![windows_subsystem = "windows"]
use std::{env, fs, io::{self, Read, Write}, path::PathBuf, thread, time::Duration};

fn main() {
    let root = PathBuf::from(env::var_os("FLEETOP_HOME").unwrap());
    let args: Vec<_> = env::args().collect();
    let alias = &args[args.iter().position(|arg| arg == "--").unwrap() + 1];
    if args.iter().any(|arg| arg == "-G") {
        let mut log = fs::File::options().create(true).append(true).open(root.join(format!("{alias}.resolutions"))).unwrap();
        writeln!(log, "resolved").unwrap();
        let config = fs::read_to_string(root.join(format!(".ssh/{alias}.conf"))).unwrap_or_default();
        if root.join(format!("{alias}.slow")).exists() { thread::sleep(Duration::from_secs(2)); }
        if root.join(format!("{alias}.unresolved")).exists() { std::process::exit(1); }
        for line in config.lines().filter(|line| line.starts_with("hostname ") || line.starts_with("user ") || line.starts_with("port ")) {
            println!("{line}");
        }
        if !config.lines().any(|l| l.starts_with("user ")) {
            let user = if alias == "pat-login" { "pat" } else { "lee" };
            println!("user {user}");
        }
        return;
    }
    println!("@fleetop:plain");
    io::stdout().flush().unwrap();
    let mut length = String::new();
    io::stdin().read_line(&mut length).unwrap();
    let mut script = String::new();
    io::stdin().take(length.trim().parse().unwrap()).read_to_string(&mut script).unwrap();
    assert!(script.contains("@fleetop:end"));
    let active = fs::File::create(root.join(format!("{alias}.active"))).unwrap();
    active.lock_shared().unwrap();
    let mut log = fs::File::options().create(true).append(true).open(root.join(format!("{alias}.sessions"))).unwrap();
    let owner = fs::File::options().create(true).write(true).open(root.join(format!("{alias}.owner"))).unwrap();
    if owner.try_lock().is_err() {
        fs::write(root.join(format!("{alias}.overlap")), "").unwrap();
    }
    writeln!(log, "collector").unwrap();
    let smoke = env::var_os("FLEETOP_UI_SMOKE").is_some();
    if alias == "offline" || (smoke && !root.join(format!("{alias}.sample")).exists()) { eprintln!("Connection refused"); return; }
    let stream = env::var_os("FLEETOP_TEST_STREAM").is_some();
    let (control, commands) = std::sync::mpsc::channel();
    thread::spawn(move || {
        loop {
            let mut line = String::new();
            if io::stdin().read_line(&mut line).unwrap() == 0 { break; }
            if control.send(line.trim().to_owned()).is_err() { break; }
        }
    });
    let paused = root.join(format!("{alias}.stream-paused"));
    let mut sending = None;
    let mut cached = None;
    let emit = |(frame, marker): (String, Option<PathBuf>)| {
        println!("{}", frame);
        io::stdout().flush().unwrap();
        if let Some(path) = marker { fs::write(path, "").unwrap(); }
    };
    let mut tick = 0;
    let mut last = String::new();
    while root.join(".ssh").exists() {
        if let Ok(command) = commands.recv_timeout(Duration::from_millis(40)) {
            let active = command.starts_with('+');
            sending = Some(active);
            if active {
                let _ = fs::remove_file(&paused);
                if let Some((at, frame)) = cached.take() {
                    if root.join(format!("{alias}.in-flight")).exists() {
                        thread::sleep(Duration::from_millis(100));
                    } else {
                        println!("@fleetop:deferred {} {}", &command[1..], std::time::Instant::now().duration_since(at).as_millis());
                    }
                    emit(frame);
                }
                let pending = root.join(format!("{alias}.history"));
                if let Ok(archive) = fs::read_to_string(&pending) {
                    fs::remove_file(pending).unwrap();
                    println!("@fleetop:history {} 40000\n{archive}", &command[1..]);
                }
                if root.join(format!("{alias}.hold-ready")).exists() { continue; }
                println!("@fleetop:ready {}", &command[1..]);
                io::stdout().flush().unwrap();
            } else {
                fs::write(&paused, "").unwrap();
            }
        }
        // Like the real collector, wait for initial demand before sampling.
        let Some(sending) = sending else { continue; };
        let path = root.join(format!("{alias}.sample"));
        let value = fs::read_to_string(&path).unwrap_or_default();
        if value.is_empty() || (last == value && !smoke && !stream) { continue; }
        last = value;
        if last == "disconnect" {
            // A reconnect must wait for the next sample, even if the test reader is delayed.
            if stream { fs::remove_file(path).unwrap(); }
            eprintln!("Connection lost");
            return;
        }
        if let Some(reason) = last.strip_prefix("failure:") { eprintln!("secret: {}", reason); return; }
        let sample = if last.starts_with("@fleetop:") {
            (last.clone(), None)
        } else {
            let Ok(mib) = last.parse::<u64>() else { continue; };
            tick += 1;
            let frame = format!("@fleetop:gpu\n0,H100,0,0,81920\n1,H100,90,100,81920\n@fleetop:gpu-status 0\n@fleetop:process\ngpu 0\ngpu 1\njob 1 1 100\nps 1 lee 0 30\n@fleetop:system\ncpu {0} 0 0 {0} 0 0 0 0\nMemTotal: {1}\nMemAvailable: 1024\n@fleetop:end", tick, mib * 1024);
            (frame, Some(root.join(format!("{alias}-{mib}.sent"))))
        };
        let collected = sample.1.as_ref().map(|path| path.with_extension(""));
        if sending { emit(sample); } else { cached = Some((std::time::Instant::now(), sample)); }
        if let Some(path) = collected { fs::write(path, "").unwrap(); }
        if smoke { thread::sleep(Duration::from_secs(1)); }
    }
}
