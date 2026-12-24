use super::chrome::{browser_ws, ensure_chrome};
use super::page::Page;
use super::{js, GEMINI_APP_URL, GEMINI_USAGE_URL, SIGNED_IN_CHECK};
use crate::cdp::Cdp;
use crate::config::Config;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct LoginSession {
    page: Page,
}

impl LoginSession {
    /// Tunggu sampai tab login benar-benar menampilkan Gemini yang sudah masuk (kotak prompt muncul).
    pub async fn wait_signed_in(&self) -> Result<(), String> {
        let expr = js(&format!(
            r#"
{SIGNED_IN_CHECK}
if (location.hostname.includes('accounts.google.com')) return 'signin';
if (!location.hostname.includes('gemini.google.com')) return '';
const box = __D('rich-textarea .ql-editor, div.ql-editor[contenteditable="true"], [contenteditable="true"][role="textbox"], input-area-v2 [contenteditable="true"]').find(__vis);
if (box && __acct) return 'ready';
return '';
"#
        ));
        let mut failures = 0u32;
        loop {
            match self.page.eval(&expr).await {
                Ok(v) => {
                    failures = 0;
                    if v.as_str() == Some("ready") {
                        return Ok(());
                    }
                }
                Err(_) => {
                    // Navigation sementara bikin eval gagal; tab dianggap tertutup kalau gagal terus ~10 dtk.
                    failures += 1;
                    if failures >= 10 {
                        return Err("Tab login tertutup sebelum login selesai.".into());
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
}

pub async fn open_gemini_login(cfg: &Config) -> Result<LoginSession, String> {
    let launched = ensure_chrome(cfg, GEMINI_APP_URL, false).await?;
    let cdp = Arc::new(Cdp::connect(&browser_ws(cfg.cdp_port).await?).await?);
    let find_target = |ts: &Value| -> Option<String> {
        ts.pointer("/targetInfos")
            .and_then(|v| v.as_array())
            .and_then(|a| {
                a.iter().find_map(|t| {
                    let is_page = t.get("type").and_then(|x| x.as_str()) == Some("page");
                    let u = t.get("url").and_then(|x| x.as_str()).unwrap_or("");
                    let login_url = u.starts_with("https://gemini.google.com/")
                        || u.starts_with("https://accounts.google.com/");
                    (is_page && login_url)
                        .then(|| t.get("targetId")?.as_str().map(String::from))
                        .flatten()
                })
            })
    };
    let mut target_id = None;
    if launched {
        for _ in 0..20 {
            if let Ok(ts) = cdp.call("Target.getTargets", json!({}), None).await {
                target_id = find_target(&ts);
            }
            if target_id.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
    let target_id = match target_id {
        Some(id) => id,
        None => cdp
            .call(
                "Target.createTarget",
                json!({ "url": GEMINI_APP_URL }),
                None,
            )
            .await?
            .get("targetId")
            .and_then(|v| v.as_str())
            .ok_or("Target.createTarget: no targetId")?
            .to_string(),
    };
    // Login window is visible on the user's desktop: keep it on-screen and in front.
    if let Ok(w) = cdp
        .call(
            "Browser.getWindowForTarget",
            json!({ "targetId": target_id }),
            None,
        )
        .await
    {
        if let Some(wid) = w.get("windowId").and_then(|v| v.as_i64()) {
            let _ = cdp
                .call(
                    "Browser.setWindowBounds",
                    json!({
                        "windowId": wid,
                        "bounds": { "left": 120, "top": 80, "width": 1280, "height": 900, "windowState": "normal" }
                    }),
                    None,
                )
                .await;
        }
    }
    let _ = cdp
        .call(
            "Target.activateTarget",
            json!({ "targetId": target_id }),
            None,
        )
        .await;
    if let Some(pid) = crate::hidden_desktop::pid_for_listening_port(cfg.cdp_port) {
        crate::hidden_desktop::focus_pid_window(pid);
    }
    // Poll tab yang sama dengan yang dibuka user, supaya login di tab itu langsung terdeteksi.
    let page = Page::attach(cdp, &target_id).await?;
    Ok(LoginSession { page })
}

// ---------- Usage ----------

fn usage_summary(raw: &str) -> Vec<String> {
    let lines: Vec<&str> = raw
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();
    let skip = |l: &str| {
        let low = l.to_lowercase();
        matches!(
            low.as_str(),
            "info" | "learn more" | "close" | "tutup" | "pelajari lebih lanjut"
        )
    };
    let start = lines.iter().position(|l| {
        let low = l.to_lowercase();
        low.contains("penggunaan saat ini") || low.contains("current usage")
    });
    let mut out = Vec::new();
    if let Some(i) = start {
        for &l in &lines[i..] {
            let low = l.to_lowercase();
            if low.starts_with("dapatkan")
                || low.starts_with("get more")
                || low.starts_with("upgrade")
                || low.contains("lebih banyak dengan")
            {
                break;
            }
            if !skip(l) {
                out.push(l.to_string());
            }
            if out.len() >= 12 {
                break;
            }
        }
    } else {
        for &l in &lines {
            let low = l.to_lowercase();
            if !skip(l)
                && (l.contains('%')
                    || low.contains("direset")
                    || low.contains("reset")
                    || low.contains("batas")
                    || low.contains("limit"))
            {
                out.push(l.to_string());
                if out.len() >= 10 {
                    break;
                }
            }
        }
    }
    out
}

pub async fn get_usage(cfg: &Config) -> Result<String, String> {
    ensure_chrome(cfg, "about:blank", true).await?;
    let ws = browser_ws(cfg.cdp_port).await?;
    let cdp = Arc::new(Cdp::connect(&ws).await?);
    let page = Page::open(cdp, GEMINI_USAGE_URL).await?;
    let result = async {
        let expr = js(&format!(
            "{SIGNED_IN_CHECK}\n{}",
            r#"
if (location.hostname.includes('accounts.google.com')) return { signin: true };
if (__signinBtn) return { signin: true };
const text = ((document.querySelector('main') || document.body).innerText || '').trim();
return { signin: false, ready: /% used|% digunakan|current usage|usage limit|penggunaan saat ini/i.test(text), text: text.slice(0, 6000) };
"#
        ));
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let v = page.eval(&expr).await.unwrap_or(Value::Null);
            if v.get("signin").and_then(|x| x.as_bool()).unwrap_or(false) {
                return Err("NOT_SIGNED_IN: Chrome belum login ke Google.".into());
            }
            if v.get("ready").and_then(|x| x.as_bool()).unwrap_or(false) {
                let raw = v.get("text").and_then(|x| x.as_str()).unwrap_or("");
                let lines = usage_summary(raw);
                if lines.is_empty() {
                    return Err("Halaman usage tidak memuat data kuota.".into());
                }
                return Ok(lines.join(" · "));
            }
            if Instant::now() >= deadline {
                let raw = v.get("text").and_then(|x| x.as_str()).unwrap_or("");
                let lines = usage_summary(raw);
                if lines.is_empty() {
                    return Err("Halaman usage tidak memuat data kuota.".into());
                }
                return Ok(lines.join(" · "));
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
    .await;
    page.close().await;
    result
}

#[cfg(test)]
mod tests {
    use super::usage_summary;

    #[test]
    fn usage_summary_extracts_quota_lines() {
        let raw = "Info\nPenggunaan saat ini\n12% digunakan\nDireset pukul 1.59\nLearn more\nBatas mingguan\n6% digunakan\nDapatkan lebih banyak kuota\nUpgrade\n";
        assert_eq!(
            usage_summary(raw),
            vec![
                "Penggunaan saat ini".to_string(),
                "12% digunakan".to_string(),
                "Direset pukul 1.59".to_string(),
                "Batas mingguan".to_string(),
                "6% digunakan".to_string(),
            ]
        );
    }

    #[test]
    fn usage_summary_falls_back_to_percent_lines() {
        let raw = "Some banner\nYou have used 40% of your limit\nReset at 3pm\nLearn more\n";
        let out = usage_summary(raw);
        assert!(out.iter().any(|l| l.contains("40%")), "{out:?}");
        assert!(out.iter().any(|l| l.contains("Reset at 3pm")), "{out:?}");
        assert!(!out.iter().any(|l| l == "Learn more"), "{out:?}");
    }
}
