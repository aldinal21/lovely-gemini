mod args;
mod cdp;
mod config;
mod gemini;
mod help;
mod hidden_desktop;

use serde_json::json;
use std::process::exit;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;

fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let (args, json) = args::strip_json_flag(raw);
    let cmd = args.first().map(String::as_str).unwrap_or("help").to_string();
    let rest: Vec<String> = args.iter().skip(1).cloned().collect();
    let want_help = rest.iter().any(|a| a == "-h" || a == "--help");

    match cmd.as_str() {
        "help" => {
            match rest.first() {
                None => print_help(&help::root(), json),
                Some(c) => match help::for_command(c) {
                    Some(t) => print_help(&t, json),
                    None => fail(&format!("Perintah tidak dikenal: {c}"), json, 2),
                },
            }
            return;
        }
        "-h" | "--help" => {
            print_help(&help::root(), json);
            return;
        }
        "schema" | "spec" => {
            print_json(&help::schema());
            return;
        }
        "version" | "-V" | "--version" => {
            if json {
                print_json(&json!({
                    "ok": true,
                    "name": "lovely-gemini",
                    "version": env!("CARGO_PKG_VERSION")
                }));
            } else {
                println!("lovely-gemini {}", env!("CARGO_PKG_VERSION"));
            }
            return;
        }
        _ => {}
    }
    if want_help {
        let key = match cmd.as_str() {
            "img" => "image",
            "quota" => "usage",
            "stop" => "close",
            other => other,
        };
        if let Some(t) = help::for_command(key) {
            print_help(&t, json);
            return;
        }
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    rt.block_on(async move {
        match cmd.as_str() {
            "login" => {
                no_args("login", &rest, json);
                cmd_login(json).await;
            }
            "image" | "img" => cmd_image(&rest, json).await,
            "models" => cmd_models(&rest, json).await,
            "usage" | "quota" => cmd_usage(&rest, json).await,
            "close" | "stop" => cmd_close(&rest, json).await,
            other => fail(
                &format!("Perintah tidak dikenal: {other}. Jalankan `lovely-gemini help` untuk daftar perintah."),
                json,
                2,
            ),
        }
    });
}

fn print_json(v: &serde_json::Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string()));
}

fn print_help(text: &str, json: bool) {
    if json {
        print_json(&json!({ "ok": true, "help": text }));
    } else {
        print!("{text}");
    }
}

fn load_config(json: bool) -> config::Config {
    config::Config::load().unwrap_or_else(|e| fail(&e, json, 1))
}

#[cfg(windows)]
async fn wait_cancel_signal() -> bool {
    use tokio::signal::windows::{ctrl_break, ctrl_c};
    let (Ok(mut c), Ok(mut b)) = (ctrl_c(), ctrl_break()) else {
        return false;
    };
    tokio::select! {
        r = c.recv() => r.is_some(),
        r = b.recv() => r.is_some(),
    }
}

#[cfg(not(windows))]
async fn wait_cancel_signal() -> bool {
    tokio::signal::ctrl_c().await.is_ok()
}

/// Ctrl+C kapan saja: hanya tutup Chrome jika proses ini sudah memegang lock (punya port).
/// Proses yang masih mengantre keluar 130 tanpa menyentuh Chrome milik proses lain.
fn install_cancel_handler(json: bool) -> (Arc<AtomicU16>, tokio::task::JoinHandle<()>) {
    let cdp_port = Arc::new(AtomicU16::new(0));
    let port = Arc::clone(&cdp_port);
    let handle = tokio::spawn(async move {
        if wait_cancel_signal().await {
            let port = port.load(Ordering::SeqCst);
            if port != 0 {
                config::log("dibatalkan Ctrl+C; menutup Chrome lovely-gemini");
                let _ = gemini::close_chrome(port).await;
            }
            if json {
                print_json(&json!({ "ok": false, "error": "Dibatalkan (Ctrl+C)." }));
            } else if port != 0 {
                eprintln!("Dibatalkan (Ctrl+C). Chrome lovely-gemini sudah ditutup.");
            } else {
                eprintln!("Dibatalkan (Ctrl+C).");
            }
            exit(130);
        }
    });
    (cdp_port, handle)
}

fn fail(msg: &str, json: bool, code: i32) -> ! {
    if json {
        print_json(&json!({ "ok": false, "error": msg }));
    } else {
        eprintln!("Error: {msg}");
    }
    exit(code);
}

fn no_args(cmd: &str, rest: &[String], json: bool) {
    if let Some(a) = rest.first() {
        fail(&format!("Perintah {cmd} tidak menerima argumen: {a}"), json, 2);
    }
}

struct RunLock {
    _file: std::fs::File,
}

// Antre antar proses supaya dua panggilan paralel tidak berebut Chrome/Gemini.
fn acquire_lock(json: bool) -> RunLock {
    let dir = config::base_dir();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        fail(&format!("Gagal membuat {}: {e}", dir.display()), json, 1);
    }
    let path = dir.join("run.lock");
    let file = match std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&path)
    {
        Ok(f) => f,
        Err(e) => fail(&format!("Gagal membuka lock {}: {e}", path.display()), json, 1),
    };
    if let Err(e) = file.lock() {
        fail(&format!("Gagal mengunci {}: {e}", path.display()), json, 1);
    }
    RunLock { _file: file }
}

// Chrome hanya hidup selama perintah berjalan; selalu ditutup begitu perintah selesai.
// close_chrome juga membersihkan Chrome yang nyangkut / sisa proses yang mati di tengah jalan.
async fn cleanup_chrome(cfg: &config::Config) {
    if let Err(e) = gemini::close_chrome(cfg.cdp_port).await {
        config::log(&format!("close chrome gagal: {e}"));
    }
}

async fn cmd_login(json: bool) {
    let cfg = load_config(json);
    let (cancel_port, cancel) = install_cancel_handler(json);
    tokio::task::yield_now().await;
    let _lock = acquire_lock(json);
    cancel_port.store(cfg.cdp_port, Ordering::SeqCst);
    let res = async {
        let session = gemini::open_gemini_login(&cfg)
            .await
            .map_err(|e| format!("Gagal membuka jendela login: {e}"))?;
        if json {
            eprintln!("Menunggu login di jendela Chrome...");
        } else {
            println!("Chrome dibuka di https://gemini.google.com/app");
            println!("Login manual di jendela Chrome itu dengan akun Gemini kamu.");
            println!("Menunggu login selesai... (Ctrl+C untuk batal)");
        }
        session.wait_signed_in().await
    }
    .await;
    cleanup_chrome(&cfg).await;
    cancel.abort();
    match res {
        Ok(_) => {
            if json {
                print_json(&json!({ "ok": true, "profile_dir": cfg.profile_dir }));
            } else {
                println!(
                    "Login terdeteksi. Chrome ditutup. Sesi tersimpan di profil Chrome: {}",
                    cfg.profile_dir
                );
            }
        }
        Err(e) => fail(&e, json, 1),
    }
}

async fn cmd_image(args: &[String], json: bool) {
    let opts = match args::parse_image(args) {
        Ok(args::Parsed::Help) => {
            print_help(&help::for_command("image").unwrap_or_default(), json);
            return;
        }
        Ok(args::Parsed::Run(o)) => o,
        Err(e) => fail(&e, json, 2),
    };
    let cfg = load_config(json);
    let (cancel_port, cancel) = install_cancel_handler(json);
    tokio::task::yield_now().await;
    let _lock = acquire_lock(json);
    cancel_port.store(cfg.cdp_port, Ordering::SeqCst);
    config::progress("Membuka Chrome tersembunyi dan menyiapkan Gemini...");
    let res = gemini::generate(
        &cfg,
        gemini::GenRequest {
            prompt: opts.prompt,
            aspect_ratio: opts.aspect,
            output_dir: opts.output_dir,
            filename: opts.filename,
        },
    )
    .await;
    cleanup_chrome(&cfg).await;
    cancel.abort();
    match res {
        Ok(g) => {
            let ok = !g.files.is_empty();
            if json {
                let mut v = json!({
                    "ok": ok,
                    "files": g.files,
                    "chat_url": g.chat_url,
                    "seconds": g.seconds,
                    "text": g.text,
                    "notes": g.notes,
                });
                if !ok {
                    v["error"] = json!("Tidak ada gambar yang tersimpan (mungkin ditolak atau limit kuota).");
                }
                print_json(&v);
            } else {
                if ok {
                    println!("Tersimpan {} gambar:", g.files.len());
                    for f in &g.files {
                        println!("- {f}");
                    }
                } else {
                    println!("Tidak ada gambar yang tersimpan.");
                }
                if !g.chat_url.is_empty() {
                    println!("Chat: {}", g.chat_url);
                }
                println!("Durasi: {:.1}s", g.seconds);
                if !g.text.is_empty() {
                    let snippet: String = g.text.chars().take(500).collect();
                    println!("Balasan Gemini: {snippet}");
                }
                for n in &g.notes {
                    println!("Catatan: {n}");
                }
            }
            if !ok {
                exit(1);
            }
        }
        Err(e) => fail(&format!("Gagal generate gambar: {e}"), json, 1),
    }
}

async fn cmd_models(args: &[String], json: bool) {
    no_args("models", args, json);
    let cfg = load_config(json);
    let (cancel_port, cancel) = install_cancel_handler(json);
    tokio::task::yield_now().await;
    let _lock = acquire_lock(json);
    cancel_port.store(cfg.cdp_port, Ordering::SeqCst);
    config::progress("Membuka Chrome tersembunyi dan membaca daftar model...");
    let res = gemini::list_models(&cfg).await;
    cleanup_chrome(&cfg).await;
    cancel.abort();
    match res {
        Ok(models) => {
            if json {
                print_json(&json!({ "ok": true, "models": models }));
            } else {
                for m in models {
                    let mark = if m.current { "*" } else { " " };
                    let note = if m.disabled { " [terkunci]" } else { "" };
                    println!("{mark} {}  ({}){note}", m.label, m.id);
                }
            }
        }
        Err(e) => fail(&format!("Gagal membaca daftar model: {e}"), json, 1),
    }
}

async fn cmd_usage(args: &[String], json: bool) {
    no_args("usage", args, json);
    let cfg = load_config(json);
    let (cancel_port, cancel) = install_cancel_handler(json);
    tokio::task::yield_now().await;
    let _lock = acquire_lock(json);
    cancel_port.store(cfg.cdp_port, Ordering::SeqCst);
    config::progress("Membuka Chrome tersembunyi dan membaca ringkasan kuota...");
    let res = gemini::get_usage(&cfg).await;
    cleanup_chrome(&cfg).await;
    cancel.abort();
    match res {
        Ok(text) => {
            if json {
                print_json(&json!({ "ok": true, "usage": text }));
            } else {
                println!("{text}");
            }
        }
        Err(e) => fail(&format!("Gagal membaca usage: {e}"), json, 1),
    }
}

async fn cmd_close(args: &[String], json: bool) {
    no_args("close", args, json);
    let cfg = load_config(json);
    let (cancel_port, cancel) = install_cancel_handler(json);
    tokio::task::yield_now().await;
    let _lock = acquire_lock(json);
    cancel_port.store(cfg.cdp_port, Ordering::SeqCst);
    let was_running = gemini::chrome_present(cfg.cdp_port).await;
    let res = gemini::close_chrome(cfg.cdp_port).await;
    cancel.abort();
    match res {
        Ok(_) => {
            if json {
                print_json(&json!({ "ok": true, "running": false, "closed": was_running }));
            } else if was_running {
                println!("Chrome lovely-gemini ditutup.");
            } else {
                println!("Chrome lovely-gemini tidak sedang berjalan.");
            }
        }
        Err(e) => fail(&format!("Gagal menutup Chrome: {e}"), json, 1),
    }
}
