use super::js;
use crate::cdp::Cdp;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(super) struct Page {
    cdp: Arc<Cdp>,
    target_id: String,
    session: String,
}

impl Page {
    pub(super) async fn open(cdp: Arc<Cdp>, url: &str) -> Result<Self, String> {
        // Active tab: Gemini's image UI only renders fully in a visible tab. Quiet mode runs Chrome
        // on a hidden Windows desktop, so the active tab never steals focus from the user.
        let t = cdp
            .call("Target.createTarget", json!({ "url": "about:blank" }), None)
            .await?;
        let target_id = t
            .get("targetId")
            .and_then(|v| v.as_str())
            .ok_or("Target.createTarget: no targetId")?;
        let page = Self::attach(cdp, target_id).await?;
        if !url.is_empty() {
            page.call("Page.navigate", json!({ "url": url })).await?;
        }
        Ok(page)
    }

    pub(super) async fn attach(cdp: Arc<Cdp>, target_id: &str) -> Result<Self, String> {
        let a = cdp
            .call(
                "Target.attachToTarget",
                json!({ "targetId": target_id, "flatten": true }),
                None,
            )
            .await?;
        let session = a
            .get("sessionId")
            .and_then(|v| v.as_str())
            .ok_or("Target.attachToTarget: no sessionId")?
            .to_string();
        let page = Self {
            cdp,
            target_id: target_id.to_string(),
            session,
        };
        page.call("Page.enable", json!({})).await?;
        page.call("Runtime.enable", json!({})).await?;
        Ok(page)
    }

    pub(super) async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        self.cdp.call_session(&self.session, method, params).await
    }

    pub(super) async fn eval(&self, expression: &str) -> Result<Value, String> {
        let r = self
            .call(
                "Runtime.evaluate",
                json!({
                    "expression": expression,
                    "returnByValue": true,
                    "awaitPromise": true,
                    "userGesture": true
                }),
            )
            .await?;
        if let Some(ex) = r.get("exceptionDetails") {
            let msg = ex
                .pointer("/exception/description")
                .and_then(|v| v.as_str())
                .unwrap_or("JS exception");
            return Err(format!("eval error: {msg}"));
        }
        Ok(r.pointer("/result/value").cloned().unwrap_or(Value::Null))
    }

    pub(super) async fn close(self) {
        let _ = self
            .cdp
            .call(
                "Target.closeTarget",
                json!({ "targetId": self.target_id }),
                None,
            )
            .await;
    }
}

// JS click works without OS window focus (hidden desktop / background automation).
pub(super) async fn click_finder(
    page: &Page,
    finder: &str,
    timeout: Duration,
) -> Result<bool, String> {
    let body = format!(
        r#"
const el = ({finder});
if (!el) return false;
const r = el.getBoundingClientRect();
if (r.width < 1 || r.height < 1) return false;
try {{ el.scrollIntoView({{ block: 'center', inline: 'center' }}); }} catch (e) {{}}
el.click();
return true;
"#
    );
    let expr = js(&body);
    let deadline = Instant::now() + timeout;
    loop {
        if page.eval(&expr).await?.as_bool() == Some(true) {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

pub(super) async fn dismiss_overlay(page: &Page) {
    let _ = page
        .eval(&js(r#"
const b = __D('.cdk-overlay-backdrop').find(e => e.getBoundingClientRect().width > 0);
if (b) { b.click(); return true; }
return false;
"#))
        .await;
}

// Type via DOM execCommand so it works without OS window focus (hidden desktop Chrome).
pub(super) async fn fill_composer(page: &Page, text: &str, clear: bool) -> Result<(), String> {
    let prompt_json = serde_json::to_string(text).map_err(|e| e.to_string())?;
    let clear_js = if clear {
        "try { document.execCommand('selectAll', false, null); document.execCommand('delete', false, null); } catch (e) {}"
    } else {
        ""
    };
    let insert_js = js(&format!(
        r#"
const box = __D('rich-textarea .ql-editor, div.ql-editor[contenteditable="true"], [contenteditable="true"][role="textbox"], input-area-v2 [contenteditable="true"]').find(e => {{ const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0; }});
if (!box) return false;
box.focus();
{clear_js}
let ok = false;
try {{ ok = document.execCommand('insertText', false, {prompt_json}); }} catch (e) {{}}
return ok && (box.innerText || '').trim().length > 0;
"#
    ));
    let inserted = page.eval(&insert_js).await.unwrap_or(Value::Bool(false));
    if inserted.as_bool() == Some(true) {
        Ok(())
    } else {
        Err("Gagal mengetik prompt ke composer Gemini.".into())
    }
}

pub(super) async fn wait_replies_grew(
    page: &Page,
    earlier: u64,
    timeout: Duration,
) -> Result<bool, String> {
    let deadline = Instant::now() + timeout;
    let expr = js("return __D('model-response').length;");
    loop {
        let n = page
            .eval(&expr)
            .await
            .ok()
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        if n > earlier {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}
