use super::chrome::{browser_ws, ensure_chrome};
use super::page::{click_finder, dismiss_overlay, fill_composer, wait_replies_grew, Page};
use super::{js, js_async, ASPECTS, COMPOSER, GEMINI_IMAGE_URL, SIGNED_IN_CHECK};
use crate::cdp::Cdp;
use crate::config::{self, Config};
use base64::Engine;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct GenRequest {
    pub prompt: String,
    pub aspect_ratio: Option<String>,
    pub output_dir: Option<String>,
    pub filename: Option<String>,
}

#[derive(Debug)]
pub struct GenResult {
    pub files: Vec<String>,
    pub chat_url: String,
    pub seconds: f64,
    pub notes: Vec<String>,
    pub text: String,
}

// ---------- Naming helpers ----------

fn slug(text: &str) -> String {
    let mut s = String::new();
    for ch in text.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            s.push(ch);
        } else if !s.is_empty() && !s.ends_with('-') {
            s.push('-');
        }
        if s.len() >= 48 {
            break;
        }
    }
    let s = s.trim_matches('-').to_string();
    if s.is_empty() {
        "image".into()
    } else {
        s
    }
}

fn sanitize_filename(name: &str) -> String {
    let name = name.trim();
    let stem = match name.rsplit_once('.') {
        Some((a, b)) if b.len() <= 5 && !a.is_empty() => a,
        _ => name,
    };
    let mut out = String::new();
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ' ') {
            out.push(ch);
        } else {
            out.push('_');
        }
        if out.len() >= 80 {
            break;
        }
    }
    let out = out.trim_matches(|c: char| c == ' ' || c == '.').to_string();
    let up = out.to_ascii_uppercase();
    let reserved = matches!(up.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((up.starts_with("COM") || up.starts_with("LPT"))
            && up.len() == 4
            && matches!(up.as_bytes()[3], b'1'..=b'9'));
    if reserved {
        format!("_{out}")
    } else {
        out
    }
}

fn cleanup_stale_dirs(dir: &Path) -> usize {
    let mut removed = 0;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with("job-")
                && std::fs::remove_dir_all(e.path()).is_ok()
            {
                removed += 1;
            }
        }
    }
    removed
}

fn free_path(dir: &Path, base: &str, ext: &str) -> PathBuf {
    let mut p = dir.join(format!("{base}{ext}"));
    let mut n = 2;
    while p.exists() {
        p = dir.join(format!("{base}-{n}{ext}"));
        n += 1;
    }
    p
}

fn is_progress_text(text: &str) -> bool {
    let t = text.trim().to_lowercase();
    [
        "membuat gambar anda",
        "membuat gambar",
        "creating your image",
        "creating image",
        "drafting",
        "evaluating",
        "menggambar",
        "sedang membuat",
    ]
    .iter()
    .any(|p| t.starts_with(p))
}

fn is_partial(name: &str) -> bool {
    let n = name.to_lowercase();
    n.ends_with(".crdownload") || n.ends_with(".tmp") || n.ends_with(".download")
}

async fn wait_for_download(dir: &Path, timeout: Duration) -> Result<PathBuf, String> {
    let deadline = Instant::now() + timeout;
    let mut prev: Option<(PathBuf, u64, Instant)> = None;
    loop {
        let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if !p.is_file() || is_partial(&e.file_name().to_string_lossy()) {
                    continue;
                }
                if let Ok(md) = e.metadata() {
                    if md.len() > 0 {
                        let m = md.modified().unwrap_or(std::time::UNIX_EPOCH);
                        files.push((p, md.len(), m));
                    }
                }
            }
        }
        files.sort_by_key(|(_, _, m)| *m);
        if let Some((path, len, _)) = files.last().cloned() {
            match &prev {
                Some((p, l, since)) if *p == path && *l == len => {
                    if since.elapsed() >= Duration::from_millis(600) {
                        return Ok(path);
                    }
                }
                _ => prev = Some((path, len, Instant::now())),
            }
        }
        if Instant::now() >= deadline {
            return Err("file download tidak muncul".into());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

// ---------- Image generation ----------

async fn capture_preview(page: &Page, idx: usize) -> Result<(Vec<u8>, String), String> {
    let body = r#"
const resp = __D('model-response').at(-1);
const card = resp ? __D('generated-image', resp)[__IDX__] : null;
const img = card ? __D('img', card).find(i => i.complete && i.naturalWidth > 200) : null;
if (!img) return null;
const src = img.currentSrc || img.src;
try {
  const res = await fetch(src, { credentials: 'include' });
  if (res.ok) {
    const buf = new Uint8Array(await res.arrayBuffer());
    if (buf.length > 1000) {
      let bin = '';
      const chunk = 0x8000;
      for (let i = 0; i < buf.length; i += chunk) bin += String.fromCharCode.apply(null, buf.subarray(i, i + chunk));
      return { b64: btoa(bin), mime: res.headers.get('content-type') || 'image/png' };
    }
  }
} catch (e) {}
try {
  const c = document.createElement('canvas');
  c.width = img.naturalWidth; c.height = img.naturalHeight;
  c.getContext('2d').drawImage(img, 0, 0);
  return { b64: c.toDataURL('image/png').split(',')[1], mime: 'image/png' };
} catch (e) { return null; }
"#
    .replace("__IDX__", &idx.to_string());
    let v = page.eval(&js_async(&body)).await?;
    let b64 = v
        .get("b64")
        .and_then(|x| x.as_str())
        .ok_or("preview gambar tidak tersedia")?;
    let mime = v
        .get("mime")
        .and_then(|x| x.as_str())
        .unwrap_or("image/png")
        .to_string();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| e.to_string())?;
    Ok((bytes, mime))
}

async fn download_image(
    page: &Page,
    idx: usize,
    dl_dir: &Path,
    output_dir: &Path,
    base: &str,
    total: usize,
) -> Result<(PathBuf, bool), String> {
    let idx_s = idx.to_string();

    // Hovering is only CSS/JS; JS mouse events work without OS window focus.
    let card_finder = r#"(() => { const resp = __D('model-response').at(-1); if (!resp) return null; return __D('generated-image', resp)[__IDX__] || null; })()"#
        .replace("__IDX__", &idx_s);
    let hover_js = js(&format!(
        r#"
const card = ({card_finder});
if (!card) return false;
try {{ card.scrollIntoView({{ block: 'center' }}); }} catch (e) {{}}
card.dispatchEvent(new MouseEvent('mouseover', {{ bubbles: true }}));
card.dispatchEvent(new MouseEvent('mouseenter', {{ bubbles: false }}));
return true;
"#
    ));
    let _ = page.eval(&hover_js).await;
    tokio::time::sleep(Duration::from_millis(450)).await;

    let more = r#"(() => {
      const resp = __D('model-response').at(-1);
      if (!resp) return null;
      const card = __D('generated-image', resp)[__IDX__];
      if (!card) return null;
      const btns = __D('button', card);
      return btns.find(b => /more options|opsi lain|opsi lainnya|más opciones|plus d'options|weitere optionen/i.test((b.getAttribute('aria-label') || '') + ' ' + (b.title || '') + ' ' + (b.innerText || ''))) || null;
    })()"#
    .replace("__IDX__", &idx_s);

    if click_finder(page, &more, Duration::from_secs(6)).await? {
        tokio::time::sleep(Duration::from_millis(450)).await;
        let dl_item = r#"(() => {
          const items = __D('[role="menuitem"]');
          const label = (m) => (m.getAttribute('aria-label') || '') + ' ' + (m.innerText || '');
          return items.find(m => /^(download|unduh)/i.test(label(m).trim())) || items.find(m => /download|unduh/i.test(label(m))) || null;
        })()"#;
        if click_finder(page, dl_item, Duration::from_secs(4)).await? {
            match wait_for_download(dl_dir, Duration::from_secs(60)).await {
                Ok(downloaded) => {
                    let ext = downloaded
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| format!(".{e}"))
                        .unwrap_or_else(|| ".png".into());
                    let name = if total > 1 {
                        format!("{base}-{}", idx + 1)
                    } else {
                        base.to_string()
                    };
                    let final_path = free_path(output_dir, &name, &ext);
                    if std::fs::rename(&downloaded, &final_path).is_err() {
                        let _ = std::fs::copy(&downloaded, &final_path);
                        let _ = std::fs::remove_file(&downloaded);
                    }
                    if final_path.exists() {
                        return Ok((final_path, false));
                    }
                    config::log("download moved failed; falling back to preview");
                }
                Err(e) => {
                    config::log(&format!(
                        "download button failed: {e}; falling back to preview"
                    ));
                    dismiss_overlay(page).await;
                }
            }
        }
    }

    let (bytes, mime) = capture_preview(page, idx).await?;
    let ext = match mime.as_str() {
        "image/jpeg" => ".jpg",
        "image/webp" => ".webp",
        _ => ".png",
    };
    let name = if total > 1 {
        format!("{base}-{}-preview", idx + 1)
    } else {
        format!("{base}-preview")
    };
    let path = free_path(output_dir, &name, ext);
    std::fs::write(&path, bytes).map_err(|e| format!("gagal menulis preview: {e}"))?;
    Ok((path, true))
}

struct GenJob<'a> {
    prompt: &'a str,
    aspect: Option<&'a str>,
    filename: Option<&'a str>,
    dl_dir: &'a Path,
    output_dir: &'a Path,
    started: Instant,
}

async fn run_generate(page: &Page, cfg: &Config, job: &GenJob<'_>) -> Result<GenResult, String> {
    let GenJob {
        prompt,
        aspect,
        filename,
        dl_dir,
        output_dir,
        started,
    } = *job;
    let mut notes: Vec<String> = Vec::new();
    config::log(&format!("generate start (aspect={aspect:?})"));
    page.call("Page.navigate", json!({ "url": GEMINI_IMAGE_URL }))
        .await?;

    let ready_js = js(&format!(
        r#"
{SIGNED_IN_CHECK}
if (location.hostname.includes('accounts.google.com')) return 'signin';
if (__signinBtn) return 'signin';
const box = __D('rich-textarea .ql-editor, div.ql-editor[contenteditable="true"], [contenteditable="true"][role="textbox"], input-area-v2 [contenteditable="true"]').find(__vis);
if (box) return 'ready';
return '';
"#
    ));
    let deadline = Instant::now() + Duration::from_secs(40);
    let state = loop {
        let s = page
            .eval(&ready_js)
            .await
            .unwrap_or(Value::Null)
            .as_str()
            .unwrap_or("")
            .to_string();
        if s == "ready" || s == "signin" || Instant::now() >= deadline {
            break s;
        }
        tokio::time::sleep(Duration::from_millis(700)).await;
    };
    if state == "signin" {
        return Err("NOT_SIGNED_IN: Chrome belum login ke Google. Jalankan `lovely-gemini login`, lalu login manual di jendela Chrome yang terbuka.".into());
    }
    if state != "ready" {
        let url = page
            .eval("location.href")
            .await
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default();
        return Err(format!(
            "Kotak prompt Gemini tidak muncul di {url}. Mungkin belum login atau tampilan Gemini berubah."
        ));
    }
    config::log("generate: prompt box ready");
    config::progress("Mengisi prompt dan mengirim ke Gemini...");

    let earlier = page
        .eval(&js("return __D('model-response').length;"))
        .await
        .ok()
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    if !click_finder(page, COMPOSER, Duration::from_secs(15)).await? {
        return Err("Kotak prompt Gemini tidak bisa diklik.".into());
    }
    tokio::time::sleep(Duration::from_millis(400)).await;

    let mut full_prompt = prompt.to_string();
    fill_composer(page, &full_prompt, false).await?;

    if let Some(a) = aspect {
        // Gemini shows the aspect control once the composer has text.
        let aspect_btn = r#"(() => __D('button').find(e => /aspect ratio|rasio aspek|アスペクト比|aspecto|seitenverhältnis/i.test(e.getAttribute('aria-label') || '') && e.getBoundingClientRect().width > 0))()"#;
        let mut aspect_ok = false;
        if click_finder(page, aspect_btn, Duration::from_secs(8)).await? {
            tokio::time::sleep(Duration::from_millis(400)).await;
            let item = format!(
                r#"(() => __D('[role="menuitemradio"][aria-label="{a}"]').find(e => e.getBoundingClientRect().width > 0))()"#
            );
            if click_finder(page, &item, Duration::from_secs(3)).await? {
                aspect_ok = true;
                tokio::time::sleep(Duration::from_millis(350)).await;
            } else {
                dismiss_overlay(page).await;
            }
        }
        if aspect_ok {
            notes.push(format!("Aspect ratio {a} dipilih lewat kontrol Gemini."));
        } else {
            full_prompt.push_str(&format!("\n\nAspect ratio: {a}."));
            notes.push(format!(
                "Kontrol aspect ratio tidak ketemu; rasio {a} diminta lewat teks prompt."
            ));
            fill_composer(page, &full_prompt, true).await?;
        }
    }
    tokio::time::sleep(Duration::from_millis(500)).await;

    let send_btn = r#"(() => {
      const vis = (e) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0; };
      return __D('button').find(b => vis(b) && !b.disabled && /^(send|kirim|submit|senden|enviar|envoyer|invia|送信|전송|إرسال)/i.test((b.getAttribute('aria-label') || '').trim()));
    })()"#;
    let mut sent = false;
    if click_finder(page, send_btn, Duration::from_secs(4)).await? {
        sent = wait_replies_grew(page, earlier, Duration::from_secs(8)).await?;
    }
    if !sent {
        let comp_text = page
            .eval(&js(r#"const box = __D('rich-textarea .ql-editor, div.ql-editor[contenteditable="true"], [contenteditable="true"][role="textbox"]')[0]; return box ? (box.innerText || '').slice(0, 200) : '';"#))
            .await
            .unwrap_or(Value::Null);
        return Err(format!(
            "Prompt tidak terkirim (model-response tidak bertambah). Isi composer: {comp_text}"
        ));
    }
    config::log("generate: prompt sent");
    config::progress("Prompt terkirim; menunggu gambar dari Gemini...");

    let state_js = js(r#"
const replies = __D('model-response');
const last = replies.length > __EARLIER__ ? replies[replies.length - 1] : null;
const busy = __D('button').some(b => /^(stop|hentikan|detener|arrêter|stoppen|stopp|停止)/i.test((b.getAttribute('aria-label') || '').trim()));
let images = 0;
let cards = 0;
if (last) {
  const gen = __D('generated-image', last);
  cards = gen.length;
  for (const g of gen) {
    const img = __D('img', g).find(i => i.complete && i.naturalWidth > 200);
    if (img) images++;
  }
}
const text = last ? (last.innerText || '').replace(/^Gemini said\s*/i, '').trim() : '';
return { started: !!last, busy, images, cards, pending: Math.max(0, cards - images), text };
"#)
    .replace("__EARLIER__", &earlier.to_string());

    let timeout_secs = cfg.timeout_secs.max(30);
    let timeout_at = Instant::now() + Duration::from_secs(timeout_secs);
    let mut idle_since: Option<Instant> = None;
    let mut last_state = json!({});
    let mut last_progress = Instant::now();
    loop {
        if last_progress.elapsed() >= Duration::from_secs(10) {
            config::progress(&format!(
                "Masih menunggu Gemini... ({} dtk)",
                started.elapsed().as_secs()
            ));
            last_progress = Instant::now();
        }
        if let Ok(v) = page.eval(&state_js).await {
            if v.is_object() {
                last_state = v;
            }
            let busy = last_state["busy"].as_bool().unwrap_or(true);
            let images = last_state["images"].as_u64().unwrap_or(0);
            let pending = last_state["pending"].as_u64().unwrap_or(0);
            let text = last_state["text"].as_str().unwrap_or("");
            let started_reply = last_state["started"].as_bool().unwrap_or(false);
            // Wait out Gemini's "creating image" status text before accepting a text-only reply.
            let progress = is_progress_text(text);
            let settled = started_reply
                && !busy
                && pending == 0
                && (images > 0 || (!text.trim().is_empty() && !progress));
            if settled {
                let since = *idle_since.get_or_insert_with(Instant::now);
                let need = if images > 0 {
                    Duration::from_millis(1500)
                } else {
                    Duration::from_secs(5)
                };
                if since.elapsed() >= need {
                    break;
                }
            } else {
                idle_since = None;
            }
        }
        if Instant::now() >= timeout_at {
            let text = last_state["text"].as_str().unwrap_or("");
            let snippet: String = text.chars().take(300).collect();
            return Err(format!(
                "Timeout menunggu balasan Gemini ({timeout_secs} dtk). Balasan terakhir: {}",
                snippet
            ));
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }

    let images_count = last_state["images"].as_u64().unwrap_or(0) as usize;
    let reply_text = last_state["text"].as_str().unwrap_or("").to_string();
    let chat_url = page
        .eval("location.href")
        .await
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default();
    config::log(&format!("generate: reply done, images={images_count}"));

    if images_count == 0 {
        notes.push("Gemini membalas tanpa gambar (mungkin penolakan atau limit kuota).".into());
        return Ok(GenResult {
            files: vec![],
            chat_url,
            seconds: started.elapsed().as_secs_f64(),
            notes,
            text: reply_text,
        });
    }

    let base = filename
        .filter(|s| !s.trim().is_empty())
        .map(sanitize_filename)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| slug(prompt));

    config::progress(&format!("Menyimpan {images_count} gambar..."));
    let mut files = Vec::new();
    for idx in 0..images_count {
        match download_image(page, idx, dl_dir, output_dir, &base, images_count).await {
            Ok((path, used_preview)) => {
                if used_preview {
                    notes.push(format!(
                        "Gambar {}: tombol Download gagal, pakai preview dari halaman.",
                        idx + 1
                    ));
                }
                files.push(path.to_string_lossy().into_owned());
            }
            Err(e) => notes.push(format!("Gambar {}: gagal disimpan ({e}).", idx + 1)),
        }
    }

    Ok(GenResult {
        files,
        chat_url,
        seconds: started.elapsed().as_secs_f64(),
        notes,
        text: reply_text,
    })
}

pub async fn generate(cfg: &Config, req: GenRequest) -> Result<GenResult, String> {
    let started = Instant::now();
    let prompt = req.prompt.trim().to_string();
    if prompt.is_empty() {
        return Err("prompt kosong".into());
    }
    let aspect = req
        .aspect_ratio
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            let d = cfg.default_aspect.trim().to_string();
            if d.is_empty() {
                None
            } else {
                Some(d)
            }
        });
    if let Some(a) = &aspect {
        if !ASPECTS.contains(&a.as_str()) {
            return Err(format!(
                "aspect_ratio tidak didukung: {a} (pilih: {})",
                ASPECTS.join(", ")
            ));
        }
    }
    let output_dir = PathBuf::from(
        req.output_dir
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| cfg.output_dir.clone()),
    );
    std::fs::create_dir_all(&output_dir)
        .map_err(|e| format!("Gagal membuat output_dir {}: {e}", output_dir.display()))?;

    // Sisa job-* dari proses yang mati di tengah jalan dibersihkan saat lock dipegang.
    let _ = cleanup_stale_dirs(&config::downloads_dir());

    ensure_chrome(cfg, "about:blank", true).await?;
    let ws = browser_ws(cfg.cdp_port).await?;
    let cdp = Arc::new(Cdp::connect(&ws).await?);

    let dl_dir = config::downloads_dir().join(format!("job-{}", config::now_millis()));
    std::fs::create_dir_all(&dl_dir).map_err(|e| format!("downloads dir: {e}"))?;
    let job = GenJob {
        prompt: &prompt,
        aspect: aspect.as_deref(),
        filename: req.filename.as_deref(),
        dl_dir: &dl_dir,
        output_dir: &output_dir,
        started,
    };
    let result = async {
        cdp.call(
            "Browser.setDownloadBehavior",
            json!({ "behavior": "allow", "downloadPath": dl_dir.to_string_lossy() }),
            None,
        )
        .await
        .map_err(|e| format!("Browser.setDownloadBehavior gagal: {e}"))?;
        let page = Page::open(cdp.clone(), "").await?;
        let r = run_generate(&page, cfg, &job).await;
        page.close().await;
        r
    }
    .await;
    let _ = std::fs::remove_dir_all(&dl_dir);
    config::log(&format!(
        "generate end ok={}",
        result
            .as_ref()
            .map(|r| !r.files.is_empty())
            .unwrap_or(false)
    ));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_basics() {
        assert_eq!(slug("A red fox, snowy forest!"), "a-red-fox-snowy-forest");
        assert_eq!(slug("   "), "image");
        assert_eq!(sanitize_filename("cat.png"), "cat");
        assert_eq!(sanitize_filename("my cat: v2"), "my cat_ v2");
        assert_eq!(sanitize_filename("CON"), "_CON");
        assert_eq!(sanitize_filename("com1.png"), "_com1");
        assert_eq!(sanitize_filename("COM0"), "COM0");
    }

    #[test]
    fn stale_job_dirs_are_removed_but_other_files_kept() {
        let dir = std::env::temp_dir().join(format!("lovely-gemini-stale-{}", config::now_millis()));
        std::fs::create_dir_all(dir.join("job-1")).unwrap();
        std::fs::create_dir_all(dir.join("job-2")).unwrap();
        std::fs::write(dir.join("job-2").join("x.crdownload"), b"x").unwrap();
        std::fs::write(dir.join("keep.txt"), b"keep").unwrap();
        assert_eq!(cleanup_stale_dirs(&dir), 2);
        assert!(!dir.join("job-1").exists());
        assert!(!dir.join("job-2").exists());
        assert!(dir.join("keep.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn free_path_avoids_overwrite() {
        let dir = std::env::temp_dir().join(format!("lovely-gemini-test-{}", config::now_millis()));
        std::fs::create_dir_all(&dir).unwrap();
        let p1 = free_path(&dir, "cat", ".png");
        std::fs::write(&p1, b"x").unwrap();
        let p2 = free_path(&dir, "cat", ".png");
        assert_ne!(p1, p2);
        assert!(p2.ends_with("cat-2.png"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn progress_and_partial_detection() {
        assert!(is_progress_text("Membuat gambar Anda..."));
        assert!(is_progress_text("Creating your image"));
        assert!(!is_progress_text("Gambar Anda sudah siap."));
        assert!(is_partial("photo.jpeg.crdownload"));
        assert!(!is_partial("photo.jpeg"));
    }

    #[tokio::test]
    async fn rejects_unsupported_aspect_before_launching() {
        let cfg = Config::default();
        let err = generate(
            &cfg,
            GenRequest {
                prompt: "a banana".into(),
                aspect_ratio: Some("21:9".into()),
                output_dir: None,
                filename: None,
            },
        )
        .await
        .unwrap_err();
        assert!(err.contains("aspect_ratio tidak didukung"), "{err}");
    }
}
