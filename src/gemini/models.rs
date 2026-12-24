use super::chrome::{browser_ws, ensure_chrome};
use super::page::{click_finder, Page};
use super::{js, GEMINI_APP_URL, SIGNED_IN_CHECK};
use crate::cdp::Cdp;
use crate::config::Config;
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Serialize)]
pub struct ModelInfo {
    pub id: String,
    pub label: String,
    pub current: bool,
    pub disabled: bool,
}

const PICKER: &str = r#"(() => __D('button.input-area-switch, [data-test-id="bard-mode-menu-button"]').find(e => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0; }))()"#;

/// Baca daftar model chat langsung dari pemilih mode di halaman Gemini (bukan hardcode).
pub async fn list_models(cfg: &Config) -> Result<Vec<ModelInfo>, String> {
    ensure_chrome(cfg, "about:blank", true).await?;
    let ws = browser_ws(cfg.cdp_port).await?;
    let cdp = Arc::new(Cdp::connect(&ws).await?);
    let page = Page::open(cdp, GEMINI_APP_URL).await?;
    let result = async {
        let ready_js = js(&format!(
            r#"
{SIGNED_IN_CHECK}
if (location.hostname.includes('accounts.google.com')) return 'signin';
if (__signinBtn) return 'signin';
if (__D('button.input-area-switch, [data-test-id="bard-mode-menu-button"]').some(__vis)) return 'ready';
return '';
"#
        ));
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            match page.eval(&ready_js).await.unwrap_or(Value::Null).as_str() {
                Some("ready") => break,
                Some("signin") => {
                    return Err("NOT_SIGNED_IN: Chrome belum login ke Google. Jalankan `lovely-gemini login`, lalu login manual di jendela Chrome yang terbuka.".into())
                }
                _ if Instant::now() >= deadline => {
                    return Err("Pemilih model Gemini tidak muncul (belum login atau tampilan Gemini berubah).".into())
                }
                _ => tokio::time::sleep(Duration::from_millis(500)).await,
            }
        }

        if !click_finder(&page, PICKER, Duration::from_secs(8)).await? {
            return Err("Tombol pemilih model Gemini tidak bisa diklik.".into());
        }

        let items_js = js(r#"
const items = __D('gem-menu-item[role="menuitemradio"], [role="menuitemradio"]').filter(e => {
  const r = e.getBoundingClientRect();
  return r.width > 0 && r.height > 0 && e.getAttribute('data-mode-id');
});
return items.map(e => {
  const lines = (e.innerText || '').split('\n').map(s => s.trim()).filter(Boolean);
  return {
    id: e.getAttribute('data-mode-id') || '',
    label: lines.join(' — '),
    current: e.getAttribute('aria-checked') === 'true',
    disabled: e.getAttribute('aria-disabled') === 'true'
  };
});
"#);
        // Item menu muncul bertahap (mis. 3 dulu, sisanya nyusul). Tunggu sampai daftar stabil
        // 800 ms, dengan batas total 8 dtk; kalau sudah terlanjur stabil sebagian, tetap pakai.
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut last_sig = String::new();
        let mut quiet_until: Option<Instant> = None;
        let mut latest: Vec<ModelInfo> = Vec::new();
        loop {
            let v = page.eval(&items_js).await.unwrap_or(Value::Null);
            let items: Vec<ModelInfo> = v
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|x| ModelInfo {
                            id: x.get("id").and_then(|s| s.as_str()).unwrap_or("").to_string(),
                            label: x.get("label").and_then(|s| s.as_str()).unwrap_or("").to_string(),
                            current: x.get("current").and_then(|b| b.as_bool()).unwrap_or(false),
                            disabled: x.get("disabled").and_then(|b| b.as_bool()).unwrap_or(false),
                        })
                        .filter(|m| !m.id.is_empty() && !m.label.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            if !items.is_empty() {
                let sig = items
                    .iter()
                    .map(|m| {
                        format!(
                            "{}|{}|{}|{}",
                            m.id, m.label, m.current, m.disabled
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                if sig != last_sig {
                    last_sig = sig;
                    quiet_until = Some(Instant::now() + Duration::from_millis(800));
                } else if quiet_until.is_some_and(|u| Instant::now() >= u) {
                    return Ok(items);
                }
                latest = items;
            }
            if Instant::now() >= deadline {
                if latest.is_empty() {
                    return Err("Menu pemilih model Gemini tidak menampilkan pilihan.".into());
                }
                return Ok(latest);
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
    .await;
    page.close().await;
    result
}
