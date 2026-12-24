use crate::cdp::Cdp;
use crate::config::{self, Config};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

pub async fn cdp_ready(port: u16) -> bool {
    let url = format!("http://127.0.0.1:{port}/json/version");
    let fut = async {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .ok()?;
        let r = client.get(&url).send().await.ok()?;
        if !r.status().is_success() {
            return Some(false);
        }
        // Pastikan benar endpoint CDP, bukan server HTTP lain yang kebetulan 200.
        let v: Value = r.json().await.ok()?;
        Some(v.get("webSocketDebuggerUrl").and_then(|x| x.as_str()).is_some())
    };
    matches!(
        tokio::time::timeout(Duration::from_secs(3), fut).await,
        Ok(Some(true))
    )
}

pub async fn browser_ws(port: u16) -> Result<String, String> {
    let url = format!("http://127.0.0.1:{port}/json/version");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|e| format!("HTTP client: {e}"))?;
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("GET {url}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("GET {url}: HTTP {}", resp.status()));
    }
    let v: Value = resp.json().await.map_err(|e| format!("parse {url}: {e}"))?;
    v.get("webSocketDebuggerUrl")
        .and_then(|x| x.as_str())
        .map(String::from)
        .ok_or_else(|| format!("webSocketDebuggerUrl tidak ada di {url}"))
}

fn launch_chrome(cfg: &Config, url: &str, quiet: bool) -> Result<u32, String> {
    let chrome = config::resolve_chrome(cfg)?;
    let profile = PathBuf::from(&cfg.profile_dir);
    std::fs::create_dir_all(&profile).map_err(|e| format!("profile_dir: {e}"))?;
    let mut args: Vec<String> = vec![
        format!("--remote-debugging-port={}", cfg.cdp_port),
        format!("--user-data-dir={}", profile.display()),
        "--remote-allow-origins=*".into(),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-session-crashed-bubble".into(),
        "--hide-crash-restore-bubble".into(),
        // Keep background tabs running at full speed while hidden.
        "--disable-background-timer-throttling".into(),
        "--disable-backgrounding-occluded-windows".into(),
        "--disable-renderer-backgrounding".into(),
        "--window-size=1280,900".into(),
    ];
    if !quiet {
        args.push("--window-position=120,80".into());
    }
    args.push(url.to_string());
    if quiet {
        // Invisible Windows desktop: no taskbar entry, no focus steal, normal (non-headless) Chrome.
        crate::hidden_desktop::spawn(&chrome, &args)
    } else {
        Command::new(&chrome)
            .args(&args)
            .spawn()
            .map(|c| c.id())
            .map_err(|e| format!("gagal menjalankan Chrome ({chrome}): {e}"))
    }
}

static ENSURE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
// PID Chrome yang diluncurkan proses ini; dipakai untuk mematikannya walau CDP port belum sempat terbuka.
static LAUNCHED_PID: AtomicU32 = AtomicU32::new(0);

fn is_browser_name(name: &str) -> bool {
    name.starts_with("chrome") || name.starts_with("msedge")
}

fn tracked_pid() -> Option<u32> {
    let pid = LAUNCHED_PID.load(Ordering::SeqCst);
    (pid != 0).then_some(pid)
}

fn clear_tracked_pid() {
    LAUNCHED_PID.store(0, Ordering::SeqCst);
}

async fn force_kill_tracked() -> Result<(), String> {
    let Some(pid) = tracked_pid() else {
        return Ok(());
    };
    let Some(name) = crate::hidden_desktop::process_name(pid) else {
        clear_tracked_pid();
        return Ok(());
    };
    if !is_browser_name(&name) {
        clear_tracked_pid();
        return Err(format!(
            "PID {pid} sekarang dipakai proses lain ({name}); tidak dibunuh."
        ));
    }
    config::log(&format!("force kill Chrome luncuran PID {pid} ({name})"));
    let _ = crate::hidden_desktop::kill_pid_tree(pid);
    for _ in 0..20 {
        if crate::hidden_desktop::process_name(pid).is_none() {
            clear_tracked_pid();
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err(format!(
        "Chrome luncuran (PID {pid}) masih hidup setelah ditutup paksa."
    ))
}

/// True when the lovely-gemini Chrome browser process has a window on the user's desktop.
pub fn chrome_on_user_desktop(cdp_port: u16) -> bool {
    crate::hidden_desktop::pid_for_listening_port(cdp_port)
        .map(crate::hidden_desktop::pid_has_window_on_current_desktop)
        .unwrap_or(false)
}

/// True kalau ada Chrome lovely-gemini di port ini (CDP merespons atau prosesnya masih memegang port).
pub async fn chrome_present(cdp_port: u16) -> bool {
    cdp_ready(cdp_port).await || crate::hidden_desktop::pid_for_listening_port(cdp_port).is_some()
}

/// Paksa tutup Chrome lovely-gemini yang nyangkut di port CDP (hanya kalau prosesnya chrome/msedge).
async fn kill_stuck_chrome(cdp_port: u16) -> Result<bool, String> {
    let Some(pid) = crate::hidden_desktop::pid_for_listening_port(cdp_port) else {
        return Ok(false);
    };
    let name = crate::hidden_desktop::process_name(pid).unwrap_or_default();
    if !is_browser_name(&name) {
        return Err(format!(
            "Port CDP {cdp_port} dipakai proses lain ({}, PID {pid}); ganti cdp_port di config.",
            if name.is_empty() { "?" } else { &name }
        ));
    }
    config::log(&format!("force kill Chrome nyangkut PID {pid} ({name}) di port {cdp_port}"));
    let killed = crate::hidden_desktop::kill_pid_tree(pid);
    if let Err(e) = killed {
        if crate::hidden_desktop::pid_for_listening_port(cdp_port).is_none() {
            return Ok(true);
        }
        return Err(format!("Gagal menutup paksa Chrome (PID {pid}): {e}"));
    }
    for _ in 0..20 {
        if crate::hidden_desktop::pid_for_listening_port(cdp_port).is_none() {
            return Ok(true);
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err(format!(
        "Chrome (PID {pid}) masih memegang port CDP {cdp_port} setelah ditutup paksa."
    ))
}

/// Gracefully closes the lovely-gemini Chrome (flushes profile/cookies); never touches the user's own Chrome.
/// Falls back to force-killing a hung Chrome that still holds the CDP port.
pub async fn close_chrome(cdp_port: u16) -> Result<(), String> {
    if !cdp_ready(cdp_port).await {
        kill_stuck_chrome(cdp_port).await?;
        force_kill_tracked().await?;
        return Ok(());
    }
    let graceful = async {
        let ws = browser_ws(cdp_port).await?;
        let cdp = Cdp::connect(&ws).await?;
        let _ = tokio::time::timeout(
            Duration::from_secs(5),
            cdp.call("Browser.close", json!({}), None),
        )
        .await;
        for _ in 0..48 {
            tokio::time::sleep(Duration::from_millis(250)).await;
            if !cdp_ready(cdp_port).await {
                return Ok(());
            }
        }
        Err("Chrome lovely-gemini yang lama tidak menutup dalam 12 detik.".to_string())
    }
    .await;
    if graceful.is_ok() {
        if let Some(pid) = tracked_pid() {
            for _ in 0..20 {
                if crate::hidden_desktop::process_name(pid).is_none() {
                    clear_tracked_pid();
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            config::log("Browser.close menutup port tetapi proses Chrome masih hidup; force kill");
        } else {
            return Ok(());
        }
    } else {
        config::log("close_chrome graceful gagal; fallback force kill");
    }
    kill_stuck_chrome(cdp_port).await?;
    force_kill_tracked().await?;
    Ok(())
}

/// Returns true if this call launched a new Chrome process. Reuses one instance; quiet = hidden desktop.
pub async fn ensure_chrome(cfg: &Config, url: &str, quiet: bool) -> Result<bool, String> {
    let _guard = ENSURE_LOCK.lock().await;
    let port = cfg.cdp_port;
    if cdp_ready(port).await {
        let is_hidden = !chrome_on_user_desktop(port);
        if is_hidden == quiet {
            return Ok(false);
        }
        // Switching between login (visible) and automation (hidden) needs a graceful restart.
        close_chrome(port).await?;
    } else {
        // Port dipegang Chrome yang hang atau sisa proses yang mati di tengah jalan: bersihkan dulu.
        kill_stuck_chrome(port).await?;
    }
    let launched_pid = launch_chrome(cfg, url, quiet)?;
    LAUNCHED_PID.store(launched_pid, Ordering::SeqCst);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if cdp_ready(port).await {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    // Jangan tinggalkan Chrome yang gagal siap (walau CDP port-nya belum sempat terbuka).
    config::log(&format!(
        "Chrome PID {launched_pid} tidak membuka CDP port {port} dalam 30 dtk; ditutup paksa"
    ));
    let tracked_res = force_kill_tracked().await;
    kill_stuck_chrome(port).await?;
    if let Err(e) = tracked_res {
        return Err(format!(
            "Chrome diluncurkan (PID {launched_pid}) tetapi CDP port {port} tidak siap dalam 30 detik; {e}"
        ));
    }
    Err(format!(
        "Chrome diluncurkan tetapi CDP port {port} tidak siap dalam 30 detik."
    ))
}
