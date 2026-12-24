use crate::config::Config;
use serde_json::{json, Value};

const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn root() -> String {
    let d = Config::default();
    format!(
        "lovely-gemini {VERSION} — CLI untuk Gemini Web (gambar + chat nanti) via Chrome asli + CDP, tanpa API key.

PEMAKAIAN
  lovely-gemini [--json] <perintah> [argumen...]
  lovely-gemini help [perintah]        Bantuan lengkap (root atau per perintah)
  lovely-gemini schema                 Spesifikasi mesin (JSON) untuk AI/agent

PERINTAH
  login                          Buka jendela Chrome untuk login Google, tunggu sampai terdeteksi
  image <prompt> [opsi]          Generate gambar (alias: img)
      -a, --aspect <rasio>         1:1 | 9:16 | 3:4 | 4:3 | 16:9  (default: config.default_aspect)
      -o, --out <dir>              Folder output (default: config.output_dir)
      -f, --name <nama>            Nama file tanpa ekstensi (default: slug dari prompt)
  models                         Daftar model chat, dibaca dinamis dari pemilih mode Gemini
  usage                          Ringkasan sisa kuota Gemini (alias: quota)
  close                          Tutup Chrome lovely-gemini yang nyangkut / sisa crash (alias: stop)
  version                        Versi (alias: -V, --version)

FLAG GLOBAL
  --json         stdout berisi satu objek JSON (semua perintah; error juga JSON;
                 help dibungkus {{\"ok\":true,\"help\":\"...\"}})
  -h, --help     Bantuan ini, atau `lovely-gemini help <perintah>`
  -V, --version  Versi

EXIT CODE
  0    sukses
  1    gagal saat jalan (belum login, timeout, Gemini menolak, config rusak, dll)
  2    argumen / perintah salah
  130  dibatalkan Ctrl+C (Chrome ditutup hanya bila perintah ini sedang memakainya)

CONTOH
  lovely-gemini login
  lovely-gemini image \"kucing oranye di hutan salju\" -a 16:9
  lovely-gemini --json image kucing oranye -a 1:1 -o C:\\out -f kucing
  lovely-gemini models
  lovely-gemini usage
  lovely-gemini close

DATA & CONFIG
  Config : ~/.lovely-gemini/config.json (opsional; file rusak/tidak valid -> exit 1)
           field: cdp_port ({cdp}), chrome_path (\"\"), profile_dir, output_dir,
                  default_aspect (\"{aspect}\"), timeout_secs ({timeout})
  Profil : {profile}  (berisi sesi login; RAHASIA, jangan dibagi)
  Output : {output}
  Log    : {log}

CATATAN
  - Tidak ada daemon: tiap perintah berdiri sendiri lalu keluar (login hanya sekali).
  - Tidak ada Chrome yang dibiarkan hidup: tiap perintah membuka Chrome khusus lovely-gemini
    (tersembunyi saat bekerja), lalu menutupnya otomatis begitu selesai (sukses maupun gagal).
  - Ctrl+C saat perintah berjalan: Chrome lovely-gemini ditutup dulu, lalu keluar dengan kode 130.
  - Mati mendadak (crash/kill): file lock lepas otomatis; Chrome sisa yang memegang port CDP
    dibersihkan oleh perintah berikutnya, atau paksa tutup lewat `lovely-gemini close`.
  - Panggilan yang memakai Chrome antre otomatis (file lock), aman dipanggil paralel.
    Ctrl+C saat masih mengantre: keluar 130 (JSON bila --json) tanpa menyentuh Chrome proses lain.
  - Prompt tidak perlu tanda kutip; flag boleh di posisi mana saja.
  - Progres langkah tampil di stderr dengan prefix [lovely-gemini]; stdout tetap bersih
    (hanya hasil akhir atau JSON), jadi aman dibaca agent.
  - Chat belum ada; `models` sudah membaca nama model secara dinamis dari UI Gemini.
  - Tidak resmi (unofficial): selector DOM bisa berubah kalau Gemini update.
",
        cdp = d.cdp_port,
        aspect = d.default_aspect,
        timeout = d.timeout_secs,
        profile = d.profile_dir,
        output = d.output_dir,
        log = crate::config::log_path().display(),
    )
}

pub fn for_command(cmd: &str) -> Option<String> {
    let d = Config::default();
    let text = match cmd {
        "login" => format!(
            "lovely-gemini login — Login Google sekali untuk profil Chrome lovely-gemini

PEMAKAIAN
  lovely-gemini [--json] login

PERILAKU
  1. Membuka jendela Chrome (terlihat) dengan profil {profile}.
  2. Kamu login manual di jendela itu.
  3. Perintah menunggu sampai login benar-benar terdeteksi (kotak prompt Gemini + menu akun
     Google dengan email), lalu Chrome ditutup otomatis dan keluar dengan exit 0.
  4. Ctrl+C untuk batal: Chrome lovely-gemini ditutup otomatis, lalu keluar dengan kode 130.
     Kalau tab login ditutup manual sebelum selesai -> exit 1.

OUTPUT (--json)
  {{\"ok\": true, \"profile_dir\": \"...\"}}
  Gagal: {{\"ok\": false, \"error\": \"...\"}}  (exit 1; batal Ctrl+C -> exit 130)
  (Progres \"Menunggu login...\" ditulis ke stderr supaya stdout tetap JSON murni.)

CATATAN
  - Cukup sekali; sesi tersimpan di profil Chrome dan dipakai semua perintah lain.
  - Panggilan lain yang memakai Chrome akan menunggu selama login berlangsung.
",
            profile = d.profile_dir
        ),
        "image" | "img" => format!(
            "lovely-gemini image — Generate gambar lewat Gemini Web

PEMAKAIAN
  lovely-gemini [--json] image <prompt...> [opsi]

ARGUMEN
  <prompt...>   Wajib. Semua kata non-flag digabung jadi satu prompt; tidak perlu tanda kutip.

OPSI
  -a, --aspect <rasio>   1:1 | 9:16 | 3:4 | 4:3 | 16:9. Default: config.default_aspect ({aspect}).
                         Kalau kontrol aspek Gemini tidak ketemu, rasio diminta lewat teks prompt.
  -o, --out <dir>        Folder penyimpanan. Default: config.output_dir ({output}).
  -f, --name <nama>      Nama file dasar tanpa ekstensi. Default: slug dari prompt.
  -h, --help             Bantuan ini.

OUTPUT (--json)
  Sukses : {{\"ok\": true, \"files\": [\"path\"], \"chat_url\": \"https://gemini.google.com/app/...\",
            \"seconds\": 30.7, \"text\": \"balasan Gemini\", \"notes\": [\"...\"]}}
  Gagal  : {{\"ok\": false, \"error\": \"...\"}}  (exit 1)
  Ditolak/limit (tanpa gambar): {{\"ok\": false, \"files\": [], \"chat_url\": \"...\", \"seconds\": ...,
            \"text\": \"...\", \"notes\": [...], \"error\": \"Tidak ada gambar yang tersimpan...\"}}  (exit 1)

CONTOH
  lovely-gemini image \"kucing oranye di hutan salju\" -a 16:9
  lovely-gemini --json image kucing oranye di hutan salju -o C:\\out -f kucing
  lovely-gemini image logo keren -a 1:1 --out ./hasil --name logo

CATATAN
  - Tiap panggilan = satu chat baru di Gemini; belum ada reference image / image editing.
  - Biasanya 15-120 detik; batas waktu config.timeout_secs ({timeout} dtk).
  - Gambar disimpan full-size (tombol Download Gemini); kalau gagal, fallback ke preview halaman.
  - Gagal sebagian (mis. 2 dari 3 gambar) tetap dianggap sukses (ok: true, files berisi yang tersimpan).
",
            aspect = d.default_aspect,
            output = d.output_dir,
            timeout = d.timeout_secs,
        ),
        "models" => String::from(
            "lovely-gemini models — Daftar model chat Gemini (dinamis dari UI)

PEMAKAIAN
  lovely-gemini [--json] models

PERILAKU
  - Membuka Gemini di Chrome, mengklik tombol pemilih mode, lalu membaca item
    [role=\"menuitemradio\"][data-mode-id] beserta labelnya.
  - Tidak ada nama model yang di-hardcode: ikut apa pun nama yang sedang dipakai Gemini.
  - Tanda * = model yang sedang aktif.

OUTPUT (--json)
  {\"ok\": true, \"models\": [{\"id\": \"56fdd199312815e2\", \"label\": \"Bantuan sehari-hari — Helium\",
    \"current\": true, \"disabled\": false}]}
  Gagal: {\"ok\": false, \"error\": \"...\"}  (exit 1)

CATATAN
  - Butuh login (sama seperti perintah lain).
",
        ),
        "usage" | "quota" => String::from(
            "lovely-gemini usage — Cek sisa kuota Gemini (alias: quota)

PEMAKAIAN
  lovely-gemini [--json] usage

PERILAKU
  Membaca halaman https://gemini.google.com/usage lalu merangkum baris kuota.

OUTPUT (--json)
  {\"ok\": true, \"usage\": \"Penggunaan saat ini · 23% digunakan · Direset pukul 1.59 · ...\"}
  Gagal: {\"ok\": false, \"error\": \"...\"}  (exit 1)
",
        ),
        "close" | "stop" => String::from(
            "lovely-gemini close — Tutup Chrome lovely-gemini, termasuk yang nyangkut (alias: stop)

PEMAKAIAN
  lovely-gemini [--json] close

PERILAKU
  - Normalnya Chrome sudah ditutup otomatis setelah tiap perintah; `close` berguna kalau proses
    mati di tengah (Ctrl+C/crash) atau Chrome nyangkut.
  - Coba tutup rapi dulu (Browser.close, profil & cookie tersimpan). Kalau CDP tidak merespons,
    paksa tutup proses chrome.exe/msedge.exe yang memegang port CDP (taskkill /T /F).
  - Tidak menyentuh Chrome milikmu sendiri. Kalau port dipakai proses non-browser -> error.
  - Kalau Chrome tidak sedang jalan, tetap sukses (exit 0).

OUTPUT (--json)
  {\"ok\": true, \"running\": false, \"closed\": true}   atau {\"ok\": true, \"running\": false, \"closed\": false}
",
        ),
        "schema" | "spec" => String::from(
            "lovely-gemini schema — Spesifikasi mesin (JSON) untuk AI/agent

PEMAKAIAN
  lovely-gemini schema

Mencetak JSON berisi semua perintah, alias, argumen, flag, nilai valid, output JSON,
exit code, lokasi config/profil, dan catatan. Cocok dibaca agent sebelum memakai CLI.
",
        ),
        "help" => String::from(
            "lovely-gemini help [perintah] — Bantuan

  lovely-gemini help            Bantuan root (semua perintah)
  lovely-gemini help image      Bantuan detail satu perintah
  lovely-gemini schema          Spesifikasi mesin (JSON) untuk AI/agent
",
        ),
        "version" => String::from(
            "lovely-gemini version — Cetak versi (alias: -V, --version)\n\nDengan --json: {\"ok\": true, \"name\": \"lovely-gemini\", \"version\": \"...\"}\n",
        ),
        _ => return None,
    };
    Some(text.to_string())
}

pub fn schema() -> Value {
    let d = Config::default();
    json!({
        "name": "lovely-gemini",
        "version": VERSION,
        "description": "CLI untuk Gemini Web (gambar + chat nanti) via Chrome asli + CDP, tanpa API key dan tanpa daemon.",
        "invocation": "lovely-gemini [--json] <command> [args...]",
        "global_flags": [
            { "flag": "--json", "description": "stdout berisi tepat satu objek JSON (sukses maupun gagal). Untuk help: {ok:true, help:\"...\"}. Progres/peringatan ke stderr." },
            { "flag": "-h, --help", "description": "Bantuan; bisa juga `lovely-gemini help <command>`." },
            { "flag": "-V, --version", "description": "Versi." }
        ],
        "exit_codes": {
            "0": "sukses",
            "1": "gagal saat menjalankan (belum login, timeout, Gemini menolak, Chrome error, config rusak, dll)",
            "2": "argumen atau perintah salah (unknown command/flag, nilai kurang, prompt kosong)",
            "130": "dibatalkan Ctrl+C; bila perintah sedang memakai Chrome, Chrome lovely-gemini ditutup dulu; bila masih mengantre lock, Chrome proses lain tidak disentuh; stdout berisi {ok:false, error:\"...\"} bila --json"
        },
        "output_contract": {
            "human": "teks biasa ke stdout; error ke stderr",
            "json": "dengan --json, stdout selalu satu objek JSON. Perintah data: selalu ada field \"ok\" (bool); sukses ok=true, gagal ok=false + \"error\". help dengan --json: {ok:true, help:\"...\"}. schema/spec selalu JSON spesifikasi (tanpa ok)."
        },
        "paths": {
            "config": "~/.lovely-gemini/config.json",
            "profile_dir": d.profile_dir,
            "output_dir": d.output_dir,
            "log": crate::config::log_path().to_string_lossy(),
            "run_lock": "~/.lovely-gemini/run.lock",
            "downloads": "~/.lovely-gemini/downloads"
        },
        "config": {
            "path": "~/.lovely-gemini/config.json",
            "optional": true,
            "validation": "Kalau file ada tapi JSON tidak valid / tipe salah / cdp_port 0 -> perintah gagal exit 1 dengan pesan jelas (tidak diam-diam memakai default).",
            "fields": [
                { "name": "cdp_port", "type": "u16", "default": d.cdp_port, "description": "Port CDP Chrome automation (beda dari banana-mcp)." },
                { "name": "chrome_path", "type": "string", "default": "", "description": "Path chrome.exe; kosong = cari otomatis (Chrome/Edge)." },
                { "name": "profile_dir", "type": "string", "default": d.profile_dir, "description": "Folder profil Chrome berisi sesi login (rahasia)." },
                { "name": "output_dir", "type": "string", "default": d.output_dir, "description": "Folder output default untuk gambar." },
                { "name": "default_aspect", "type": "string", "default": d.default_aspect, "description": "Aspect ratio default; kosongkan untuk tidak memilih." },
                { "name": "timeout_secs", "type": "u64", "default": d.timeout_secs, "description": "Batas waktu tunggu balasan Gemini (min 30)." }
            ]
        },
        "concurrency": "Perintah yang menyentuh Chrome (login, image, models, usage, close) antre lewat file lock ~/.lovely-gemini/run.lock; aman dipanggil paralel dari agent. Lock otomatis lepas kalau proses mati. Ctrl+C saat masih mengantre: keluar 130 (JSON bila --json) tanpa menyentuh Chrome proses lain.",
        "daemon": false,
        "notes": [
            "Tidak perlu daemon: tiap perintah berdiri sendiri lalu keluar. Chrome hanya hidup selama perintah berjalan (tersembunyi saat bekerja) dan ditutup otomatis begitu selesai, sukses maupun gagal.",
            "Progres langkah tampil real-time di stderr berprefix [lovely-gemini] (termasuk heartbeat tiap 10 dtk saat menunggu Gemini); stdout hanya berisi hasil akhir atau JSON, aman untuk agent.",
            "Ctrl+C saat perintah berjalan: Chrome lovely-gemini ditutup dulu (graceful, fallback force-kill), lalu proses keluar dengan kode 130; dengan --json stdout berisi {ok:false, error:\"...\"}. Saat masih mengantre lock: keluar 130 tanpa menyentuh Chrome proses lain.",
            "Crash mendadak (kill/power loss): file lock lepas otomatis; Chrome sisa yang memegang cdp_port dibersihkan otomatis oleh perintah berikutnya, atau paksa lewat `close` (graceful Browser.close, fallback taskkill /T /F hanya untuk proses chrome.exe/msedge.exe).",
            "Login sekali lewat `login` (interaktif, jendela Chrome terlihat; ditutup otomatis setelah login terdeteksi atau Ctrl+C). Perintah lain non-interaktif dan tanpa jendela.",
            "Model chat tidak di-hardcode: `models` membaca item [role=menuitemradio][data-mode-id] dari pemilih mode Gemini.",
            "Chat belum diimplementasikan; baru login, image, models, usage, close.",
            "Otomasi unofficial; selector DOM Gemini bisa berubah kapan saja."
        ],
        "commands": [
            {
                "name": "login",
                "aliases": [],
                "summary": "Buka Chrome terlihat untuk login Google manual; tunggu sampai login terdeteksi.",
                "interactive": true,
                "args": [],
                "flags": [],
                "json_success": { "ok": true, "profile_dir": "string" },
                "examples": ["lovely-gemini login"]
            },
            {
                "name": "image",
                "aliases": ["img"],
                "summary": "Generate gambar lewat Gemini Web; simpan file full-size ke disk.",
                "interactive": false,
                "args": [
                    { "name": "prompt", "type": "string", "required": true, "variadic": true, "description": "Semua token non-flag digabung dengan spasi jadi satu prompt." }
                ],
                "flags": [
                    { "flag": "-a, --aspect", "type": "enum", "values": ["1:1", "9:16", "3:4", "4:3", "16:9"], "default": d.default_aspect, "description": "Aspect ratio; fallback minta lewat teks prompt kalau kontrol UI tidak ketemu." },
                    { "flag": "-o, --out", "type": "path", "default": d.output_dir, "description": "Folder output." },
                    { "flag": "-f, --name", "type": "string", "default": "slug(prompt)", "description": "Nama file dasar tanpa ekstensi." }
                ],
                "json_success": { "ok": true, "files": ["path"], "chat_url": "string", "seconds": "number", "text": "string", "notes": ["string"] },
                "json_failure": { "ok": false, "error": "string" },
                "json_no_image": { "ok": false, "files": [], "chat_url": "string", "seconds": "number", "text": "string", "notes": ["string"], "error": "string" },
                "examples": [
                    "lovely-gemini image \"kucing oranye di hutan salju\" -a 16:9",
                    "lovely-gemini --json image kucing oranye -o C:\\out -f kucing"
                ]
            },
            {
                "name": "models",
                "aliases": [],
                "summary": "Daftar model chat dibaca dinamis dari pemilih mode Gemini (data-mode-id + label).",
                "interactive": false,
                "args": [],
                "flags": [],
                "json_success": { "ok": true, "models": [{ "id": "string", "label": "string", "current": "bool", "disabled": "bool" }] },
                "examples": ["lovely-gemini models", "lovely-gemini --json models"]
            },
            {
                "name": "usage",
                "aliases": ["quota"],
                "summary": "Baca halaman usage Gemini dan rangkum sisa kuota.",
                "interactive": false,
                "args": [],
                "flags": [],
                "json_success": { "ok": true, "usage": "string" },
                "examples": ["lovely-gemini usage"]
            },
            {
                "name": "close",
                "aliases": ["stop"],
                "summary": "Tutup Chrome lovely-gemini, termasuk yang nyangkut (graceful, fallback force-kill chrome/msedge di cdp_port).",
                "interactive": false,
                "args": [],
                "flags": [],
                "json_success": { "ok": true, "running": false, "closed": "bool" },
                "examples": ["lovely-gemini close"]
            },
            {
                "name": "schema",
                "aliases": ["spec"],
                "summary": "Cetak spesifikasi mesin ini sebagai JSON (selalu JSON).",
                "interactive": false,
                "args": [],
                "flags": [],
                "examples": ["lovely-gemini schema"]
            },
            {
                "name": "help",
                "aliases": [],
                "summary": "Bantuan root atau per perintah: `lovely-gemini help [command]`.",
                "interactive": false,
                "args": [{ "name": "command", "type": "string", "required": false }],
                "flags": [],
                "examples": ["lovely-gemini help", "lovely-gemini help image"]
            },
            {
                "name": "version",
                "aliases": ["-V", "--version"],
                "summary": "Cetak versi.",
                "interactive": false,
                "args": [],
                "flags": [],
                "json_success": { "ok": true, "name": "lovely-gemini", "version": VERSION },
                "examples": ["lovely-gemini version"]
            }
        ]
    })
}
