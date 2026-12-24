mod account;
mod chrome;
mod generate;
mod models;
mod page;

pub use account::{get_usage, open_gemini_login};
pub use chrome::{chrome_present, close_chrome};
pub use generate::{generate, GenRequest};
pub use models::list_models;

const GEMINI_IMAGE_URL: &str = "https://gemini.google.com/image";
const GEMINI_APP_URL: &str = "https://gemini.google.com/app";
const GEMINI_USAGE_URL: &str = "https://gemini.google.com/usage";
pub(crate) const ASPECTS: [&str; 5] = ["1:1", "9:16", "3:4", "4:3", "16:9"];

const DEEP: &str = r#"
const __D = (sel, root) => {
  root = root || document;
  const out = [];
  const walk = (r) => {
    if (!r || !r.querySelectorAll) return;
    r.querySelectorAll(sel).forEach(e => out.push(e));
    r.querySelectorAll('*').forEach(e => { if (e.shadowRoot) walk(e.shadowRoot); });
  };
  walk(root);
  return out;
};
"#;

const COMPOSER: &str = r#"__D('rich-textarea .ql-editor, div.ql-editor[contenteditable="true"], [contenteditable="true"][role="textbox"], input-area-v2 [contenteditable="true"]').find(e => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0; })"#;

// Halaman Gemini yang belum login juga punya kotak prompt! Jadi status login dideteksi dari
// elemen akun (avatar menu dengan email) dan tidak adanya tombol "Sign in"/"Masuk".
const SIGNED_IN_CHECK: &str = r#"
const __vis = (e) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0; };
const __acct = __D('a[href*="accounts.google.com/SignOutOptions"], a[gem-open-account-menu]').some(__vis) || __D('a[href*="accounts.google.com"]').some(a => __vis(a) && (a.innerText || '').includes('@'));
const __signinBtn = __D('a, button').some(e => __vis(e) && /^(sign in|sign in to gemini|masuk|masuk ke gemini|登录|ログイン|iniciar sesión|se connecter|anmelden)$/i.test((e.innerText || '').trim()));
"#;

fn js(body: &str) -> String {
    format!("(() => {{\n{DEEP}\n{body}\n}})()")
}

fn js_async(body: &str) -> String {
    format!("(async () => {{\n{DEEP}\n{body}\n}})()")
}

#[cfg(test)]
mod tests {
    use super::chrome::{browser_ws, cdp_ready};
    use super::page::Page;
    use crate::cdp::Cdp;
    use crate::config::{self, Config};
    use serde_json::Value;
    use std::sync::Arc;
    use std::time::Duration;

    #[tokio::test]
    #[ignore]
    async fn cdp_chrome_smoke() {
        let cfg = Config::default();
        let tmp =
            std::env::temp_dir().join(format!("lovely-gemini-cdp-smoke-{}", config::now_millis()));
        std::fs::create_dir_all(&tmp).unwrap();
        let chrome = config::resolve_chrome(&cfg).unwrap();
        let port = 9339u16;
        let mut child = std::process::Command::new(chrome)
            .args([
                "--headless=new",
                "--disable-gpu",
                "--no-first-run",
                "--remote-allow-origins=*",
                &format!("--remote-debugging-port={port}"),
                &format!("--user-data-dir={}", tmp.display()),
                "about:blank",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut ready = false;
        for _ in 0..40 {
            if cdp_ready(port).await {
                ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        assert!(ready, "chrome CDP not ready");
        let ws = browser_ws(port).await.unwrap();
        let cdp = Arc::new(Cdp::connect(&ws).await.unwrap());
        let page = Page::open(cdp.clone(), "data:text/html,<h1 id=x>hi</h1>")
            .await
            .unwrap();
        let mut v = Value::Null;
        for _ in 0..20 {
            v = page
                .eval("document.querySelector('#x') ? document.querySelector('#x').innerText : ''")
                .await
                .unwrap_or(Value::Null);
            if v.as_str() == Some("hi") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        assert_eq!(v.as_str(), Some("hi"));
        page.close().await;
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
