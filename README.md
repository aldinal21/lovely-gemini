# lovely-gemini

CLI untuk **Gemini Web** (gambar + quota, chat menyusul) — Rust, satu binary, tanpa API key.
Mengemudikan **Google Chrome asli** lewat Chrome DevTools Protocol (CDP) dengan profil terpisah; **tidak mengambil/menyalin cookie**.

Fork dari [banana-mcp](../banana-mcp). Bedanya: ini CLI, bukan MCP server — profil, port CDP, dan folder output sendiri supaya tidak bentrok dengan banana-mcp.

## Build

```powershell
cd ~\projects\lovely-gemini
cargo build --release
```

Binary: `target\release\lovely-gemini.exe`

## Pemakaian

```powershell
# 1. Login sekali (buka jendela Chrome dengan profil khusus lovely-gemini)
.\target\release\lovely-gemini.exe login
#    -> login manual di jendela Chrome yang terbuka.

# 2. Generate gambar (jendela Chrome berjalan di desktop tersembunyi)
.\target\release\lovely-gemini.exe image "kucing oranye di hutan salju" -a 16:9
#    opsi: -a/--aspect 1:1|9:16|3:4|4:3|16:9, -o/--out <dir>, -f/--name <nama>

# 3. Cek sisa kuota
.\target\release\lovely-gemini.exe usage

# 4. Daftar model chat (dinamis, dibaca dari pemilih mode di halaman Gemini)
.\target\release\lovely-gemini.exe models

# 5. Opsional kalau Chrome nyangkut / sisa Ctrl+C (normalnya ditutup otomatis tiap perintah)
.\target\release\lovely-gemini.exe close

# Bantuan lengkap & spesifikasi mesin untuk AI/agent
.\target\release\lovely-gemini.exe help
.\target\release\lovely-gemini.exe help image
.\target\release\lovely-gemini.exe schema
```

Prompt multi-kata tidak perlu tanda kutip: `lovely-gemini image kucing oranye di hutan salju`.
Flag boleh di mana saja.

## Untuk AI / agent

- **Tanpa daemon & tanpa Chrome yang dibiarkan hidup**: tiap perintah berdiri sendiri lalu keluar; Chrome hanya hidup selama perintah berjalan (tersembunyi saat bekerja) dan ditutup otomatis begitu selesai, sukses maupun gagal.
- **Tahan crash & Ctrl+C**: Ctrl+C saat perintah berjalan menutup Chrome lovely-gemini dulu lalu keluar dengan kode `130` (dengan `--json`, stdout berisi JSON error); kalau masih mengantre lock, proses tetap keluar `130` + JSON tanpa menyentuh Chrome proses aktif. Kalau proses mati mendadak (crash/kill), file lock lepas otomatis dan Chrome sisa yang memegang port CDP dibersihkan oleh perintah berikutnya; `close` memaksa tutup Chrome lovely-gemini yang nyangkut (graceful dulu, fallback `taskkill /T /F` hanya untuk `chrome.exe`/`msedge.exe`). Dilengkapi timeout berlapis untuk HTTP CDP, koneksi WebSocket, dan startup Chrome (30 dtk) supaya Chrome yang gagal terbuka dimatikan dan tidak menggantung.
- **Non-interaktif** kecuali `login` (sekali saja).
- **`--json`** (global): stdout selalu satu objek JSON `{"ok": ...}`; error juga JSON; progres langkah (prefix `[lovely-gemini]`, heartbeat tiap 10 dtk saat menunggu Gemini) ke stderr. `help` dengan `--json` menjadi `{"ok": true, "help": "..."}`; `schema` selalu JSON spesifikasi.
  Contoh: `lovely-gemini --json image kucing oranye -a 1:1` → `{"ok":true,"files":[...],"chat_url":"...","seconds":...,"text":"...","notes":[...]}`.
- **Exit code**: `0` sukses, `1` gagal saat jalan (belum login, timeout, ditolak, config rusak), `2` argumen/perintah salah, `130` dibatalkan Ctrl+C.
- **Config ketat**: `~/.lovely-gemini/config.json` opsional; kalau ada tapi rusak/tidak valid (atau `cdp_port: 0`), perintah gagal dengan pesan jelas (exit 1) — tidak diam-diam kembali ke default.
- **`schema`**: mencetak JSON semua perintah, alias, argumen, flag, nilai valid, bentuk output, exit code, lokasi config.
- **Antre otomatis**: perintah yang menyentuh Chrome diserialisasi lewat file lock `~/.lovely-gemini/run.lock`, aman dipanggil paralel.

## Model chat dinamis

Nama model Gemini (mis. Helium / Neon / Carbon) sering berubah. Karena itu `models` tidak hardcode nama apa pun:
CLI membuka Gemini, mengklik tombol pemilih mode (`button.input-area-switch` / `[data-test-id="bard-mode-menu-button"]`), lalu membaca item `[role="menuitemradio"]` beserta `data-mode-id`-nya.
Chat nanti tinggal memilih item berdasarkan `data-mode-id` atau label yang cocok — jadi ikut apa pun nama yang dipakai Gemini saat itu.

## Data & keamanan

- Config: `~/.lovely-gemini/config.json` (opsional; default: CDP port `9224`, profil `~/.lovely-gemini/chrome-profile`)
- Log: `~/.lovely-gemini/lovely-gemini.log`
- Profil Chrome: `~/.lovely-gemini/chrome-profile` — **berisi sesi login Google, jangan dibagi/di-commit**
- Default output: `~/Pictures/lovely-gemini`

## Batasan

- Sama seperti banana-mcp: otomasi web unofficial, bisa rusak kalau tampilan Gemini berubah; pakai akun sendiri dan wajar.
- Mode senyap (desktop tersembunyi) khusus Windows.
- **Chat belum diimplementasikan** — baru `login`, `image`, `usage`, `models`.
- Belum ada reference image / image editing; tiap panggilan = chat baru.
