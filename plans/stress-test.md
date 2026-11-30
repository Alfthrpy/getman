# Plan: stress test dan stack Podman di Getman

Status: fase 1 sampai 6 sudah dikerjakan di branch `feat/stress-test`.
Revisi setelah evaluasi UI/UX: lihat bagian 13 (status tiap prioritas di sana).

Yang berbeda dari rencana:

- Statistik container dibaca langsung dari cgroup Linux, bukan `podman stats`,
  supaya pengukuran tidak terganggu. Di luar Linux grafik resource tidak tampil.
- Ada `getman stack limit` untuk menyimpan limit dari CLI.
- Setiap fase tidak dipisah jadi PR; semua ada di satu branch.
- `getman load --stack` selalu memakai limit yang tersimpan.
- Fingerprint persetujuan tidak mencakup isi Dockerfile dan script yang di-mount.

## 1. Tujuan

Mengukur kinerja service sendiri dari Getman, dengan resource container yang bisa
diatur sesuai kapasitas laptop:

1. Menyalakan dan mematikan stack dari file compose repo lewat Podman.
2. Mengatur CPU dan RAM per service tanpa mengubah file di repo.
3. Menjalankan beban (virtual user, durasi, ramp-up, rate) memakai request,
   environment dan captures Getman yang sudah ada.
4. Melihat latency, error dan pemakaian resource container pada satu garis waktu.
5. Semuanya ada di CLI dan UI.

Di luar cakupan versi ini: script saat load, gRPC, WebSocket, SSE, Socket.IO,
HTTP/3, beban terdistribusi, TUI, MCP, simulasi gangguan jaringan.

## 2. Keputusan

| Hal | Keputusan |
|---|---|
| Project compose | Terpisah: `getman-<nama>-<hash path workspace>` |
| File repo | Tidak pernah diubah. Limit masuk lewat file override buatan Getman |
| Engine container | `podman` dan `podman compose` dengan provider Docker Compose |
| Setelan stack | `.getman/stack.yaml` (per mesin, di luar git) |
| Laporan load | `.getman/load/`, 20 terakhir, seperti runs |
| Istilah | "Stack" untuk container. "Environment" tetap untuk variabel |
| Library chart | Tidak ada, SVG sendiri (CSP melarang sumber luar) |
| Dependency baru | `hdrhistogram` (MIT/Apache-2.0) |

### Default yang saya pilih, silakan koreksi

- Request dihitung **gagal** jika tidak terkirim, ada check yang gagal, atau
  statusnya >= 400 padahal request tidak punya check `status`. Ini lebih ketat
  daripada `getman run`.
- Host selain loopback harus disetujui dulu (dialog di UI, `--allow-host` di CLI).
- Satu load test pada satu waktu.
- Flatpak, Android dan iOS: fitur stack disembunyikan. Flatpak butuh izin keluar
  sandbox untuk memanggil Podman, yang tidak saya sarankan.
- Linux jadi platform yang diuji. Podman di macOS dan Windows belum dijamin.

## 3. Yang sudah diuji di mesin ini

Podman 5.8.9, Docker Compose 5.6.0, rootless.

- Override `cpus: 0.5` dan memori 256 MB benar-benar diterapkan (cocok di
  `inspect` dan cgroup).
- Override gagal jika repo memakai `deploy.resources.limits.cpus` dan override
  hanya mengisi `cpus`. Mengisi kedua bentuk dengan nilai sama berhasil.
- Dengan `-f` eksplisit, `compose.override.yaml` tidak ikut dimuat.
- `podman stats --format json` mengembalikan angka sebagai teks.
- Controller cgroup: `cpu io memory pids`. Tidak ada `cpuset`.

## 4. Arsitektur

```text
crates/getman-core/src/
  stack/mod.rs        temukan file compose, baca service, jalankan up/down/status/logs
  stack/limits.rs     .getman/stack.yaml -> file override
  stack/stats.rs      sampel CPU, RAM, throttle, OOM
  load/mod.rs         opsi, event, laporan
  load/plan.rs        baca semua file sekali, tolak yang tidak didukung
  load/engine.rs      virtual user, ramp-up, jadwal rate, pembatalan
  load/stats.rs       histogram dan snapshot per detik
  load/thresholds.rs  parse dan evaluasi
crates/getman/src/
  commands/stack.rs, commands/load.rs
  server/stack.rs, server/load.rs
web/src/
  components/StackView.svelte
  components/LoadView.svelte
  components/LoadChart.svelte
  lib/stack.svelte.ts, lib/load.svelte.ts, lib/chart.ts (+ test)
```

`runner.rs` tidak diubah.

## 5. Stack

### 5.1 Setelan

```yaml
# .getman/stack.yaml
compose:
  - ../compose.yaml # relatif ke folder workspace; di sini satu tingkat di atasnya
services:
  api: { cpus: 1, memory: 512m }
  db: { cpus: 2, memory: 1g }
ready: http://localhost:8080/health   # opsional
```

File compose dicari dari folder workspace ke atas sampai root repo git
(`compose.yaml`, `compose.yml`, `docker-compose.yaml`, `docker-compose.yml`),
beserta pasangan `.override`-nya. Pengguna bisa memilih lain.

### 5.2 Override

Urutan `-f`: compose repo, override repo (jika ada), lalu
`.getman/stack.limits.yaml`. Hanya service yang diberi limit yang ditulis:

```yaml
services:
  api:
    cpus: 1
    mem_limit: 512m
    memswap_limit: 512m
    deploy:
      resources:
        limits: { cpus: "1", memory: 512m }
```

Jika `reservations` di repo lebih besar dari limit baru, override menurunkannya.
Kasus ini belum diuji (tugas fase 1).

### 5.3 Siklus hidup

- Daftar service dari `compose config --format json` (stdout saja, peringatan
  provider ada di stderr).
- `up -d --wait`, lalu cek URL `ready` jika diisi.
- `down` tanpa `-v`. Menghapus volume adalah aksi terpisah dengan konfirmasi.
- Menutup Getman tidak mematikan stack. Saat dibuka lagi, status dibaca dari
  Podman.

### 5.4 Pemeriksaan sebelum up

Tampilkan peringatan untuk:

- `container_name` tetap, atau port yang sudah dipakai (bentrok dengan stack dev)
- volume dengan `name:` tetap atau `external` (datanya **dipakai bersama** stack
  dev walau project terpisah)
- `privileged`, mount folder host, `network_mode: host`
- total limit melebihi kapasitas, atau tidak menyisakan CPU untuk generator beban

### 5.5 Keamanan

- Tidak ada yang menjalankan stack secara otomatis. Selalu perintah eksplisit.
- Repo bisa saja meng-commit `.getman/stack.yaml`, jadi persetujuan tidak boleh
  disimpan di workspace. UI dan CLI meminta persetujuan saat hash konfigurasi
  gabungan belum pernah disetujui, dan hash disimpan di folder config pengguna.
  CI memakai `--yes`.
- Script request dan MCP tidak punya akses ke fitur stack.
- Argumen ke `podman` dikirim sebagai daftar, tanpa shell.
- Membaca compose di luar folder workspace adalah pengecualian baru. Catat di
  `docs/security.md`.

## 6. Load engine

### 6.1 Persiapan sekali

Baca request, rantai folder dan environment satu kali. Saat berjalan tidak ada
baca disk (kecuali body dari file, yang juga di-cache). Setiap iterasi hanya
`prepare()` di memori, sehingga `{{$uuid}}` tetap berubah.

Ditolak di awal: request non-HTTP dan HTTP/3. Script dilewati, dengan peringatan
yang menyebut request mana, karena token yang diset lewat script tidak akan ada.

### 6.2 Model beban

- Satu **virtual user** menjalankan daftar request berurutan, berulang. Satu
  putaran = satu iterasi. Tiap user punya variabel dan captures sendiri.
- `vus`, `duration` atau `iterations`, `ramp_up`.
- `rate` (opsional): iterasi baru per detik. Dengan satu request, sama dengan
  RPS. Latency iterasi dihitung dari **jadwal** mulai, dan iterasi yang tidak
  kebagian user dilaporkan sebagai terlewat.
- Cookie: jar per user (default) atau mati. Tidak pernah ditulis ke disk.
  Biaya satu client per user diukur di fase 3.

### 6.3 Perubahan di kode yang ada

- `http.rs`: mode membuang body sambil tetap membaca sampai habis dan menghitung
  byte. Body hanya disimpan jika ada check atau capture yang membutuhkannya.
- `execute.rs`: buka `var_stack` dan `FileVars` untuk modul `load` (masih dalam
  crate yang sama).
- Auth lewat `Authenticator::send` yang sudah ada. Uji bahwa token OAuth 2.0
  tidak diminta berkali-kali secara bersamaan.
- Redirect ke host yang belum disetujui tidak diikuti.

### 6.4 Metrik

Per detik dan total, juga per request:

- request, RPS, user aktif
- latency p50, p90, p95, p99, max
- gagal, dipisah: koneksi, timeout, status, check
- jumlah per status, byte diterima
- koneksi baru dan rasio dipakai ulang (penting di HTTP/2)
- iterasi terlewat dan keterlambatan jadwal (tanda generator kewalahan)

Yang disimpan hanya agregat dan paling banyak 20 contoh kegagalan, dengan secret
disamarkan. Tidak masuk History dan Console.

Threshold: `p95<300ms`, `p99<1s`, `error_rate<1%`, `rps>200`.

### 6.5 Statistik container

Sampel tiap detik selama beban: CPU, RAM terhadap limit, `nr_throttled` dari
cgroup, dan `OOMKilled`. Tugas fase 5: pastikan field CPU mana di `podman stats`
yang menunjukkan nilai saat ini, bukan rata-rata sejak start. Kalau tidak ada,
hitung dari selisih `cpu_time`.

## 7. CLI

```sh
getman stack up [--limit api=cpus:1,mem:512m] [--yes]
getman stack status
getman stack logs [service]
getman stack down [--volumes]

getman load checkout -e local --vus 50 --duration 60s --ramp-up 10s \
  --rate 200 --threshold "p95<300ms" --threshold "error_rate<1%" \
  -r json=load.json
getman load checkout --vus 50 --duration 60s --stack   # up, uji, down
```

`--limit` berlaku untuk sekali jalan. `--stack` hanya mematikan stack yang ia
nyalakan sendiri. Exit code: 0 lolos, 1 threshold gagal, 2 tidak bisa jalan.

## 8. API server

| Endpoint | Isi |
|---|---|
| `POST /api/stack/inspect` | file, service, limit, kapasitas host, peringatan, hash |
| `POST /api/stack/limits` | simpan `.getman/stack.yaml` |
| `POST /api/stack/up`, `/down` | NDJSON keluaran compose; `up` wajib membawa hash |
| `GET /api/stack/status` | container, health, stats |
| `POST /api/stack/logs` | log satu service |
| `POST /api/load` | NDJSON: `start`, `tick`, `finish`, `error` |
| `POST /api/load/cancel` | hentikan |
| `GET /api/loads`, `POST /api/loads/read`, `/delete` | laporan tersimpan |

Polanya mengikuti `/api/run`. Bedanya, load **berhenti** jika halaman terputus.

## 9. UI

Mengikuti `DESIGN.md`: warna hanya dari `tokens.css`, satu tombol primary per
view, kontrol 30px, label sentence case, ikon dari `icons.ts`, semua bisa dipakai
dengan keyboard. Struktur `header` dan `config` meniru `RunnerView.svelte`.

### 9.1 Masuk ke view

- Tab baru `load` (per folder atau workspace) dan `stack` (satu saja, seperti
  Environments), disimpan di session seperti tab lain.
- Palette: "Load test the workspace", "Open stack".
- Menu folder: "Load test" di dekat "Run".
- Top bar: tombol ikon Stack dengan titik status saat stack menyala.

### 9.2 Stack

```text
Stack                                         [Stop]  [▶ Start]
getman-shop-3f2a · compose.yaml · running

Capacity   CPU 3 of 8      Memory 1.5 GB of 15 GB (7 GB free)

Service    CPU limit    Memory limit    Now            State
api        [ 1    ]     [ 512 ] MB      62% · 301 MB   healthy
db         [ 2    ]     [ 1024 ] MB     8% · 190 MB    healthy
redis      [ none ]     [ none ]        1% · 12 MB     running

! volume "pgdata" is shared with your other stack
[Logs: api v]                                    [Remove data…]
```

- Limit yang diubah saat stack menyala diberi tanda "Restart to apply".
- Start membuka dialog persetujuan jika konfigurasi belum pernah disetujui.
- Keadaan kosong: Podman tidak ada, compose tidak ditemukan, atau platform
  tidak didukung, masing-masing dengan langkah berikutnya.

### 9.3 Load test

```text
Load test: checkout                                    [▶ Start]
Environment [local v]  Users [50]  Duration [60] s  Ramp-up [10] s
Rate [    ] /s   Cookies [per user v]   [x] Show stack usage
Thresholds  p95 < [300] ms    errors < [1] %          [+ Add]
> Requests 3/3                    (daftar centang dan urutan, seperti Runner)

 12,480          208/s         p95 214 ms        0.3% failed
 requests        throughput    passes < 300      passes < 1%

 Latency (ms)     — p50   - - p95   ··· p99
 [grafik garis]
 Requests per second and failures
 [grafik]
 api: CPU % and memory            (jika stack menyala)
 [grafik, dengan garis limit]

 Request          Count   Failed   p50    p95    p99    max
 POST login       4,160   0        41     120    210    480
```

- Grafik berbagi sumbu waktu dan kursor, jadi lonjakan p99 bisa dibandingkan
  dengan CPU di detik yang sama.
- Tiap garis dibedakan warna **dan** pola. Nilai juga tersedia sebagai tabel.
- Tombol "Copy as command" seperti `cliCommand` di Runner.
- Riwayat: daftar hasil tersimpan, bisa dibuka lagi.
- Pemisahan `RunnerView`: daftar request (centang, urutan) diangkat jadi
  `RequestPlan.svelte` supaya dipakai bersama.

## 10. Urutan pengerjaan

Tiap fase satu PR yang bisa dipakai dan lulus pemeriksaan di `CONTRIBUTING.md`
(`cargo fmt`, `clippy --deny warnings`, `cargo test`, `npm run check`, `npm test`).

| Fase | Isi | Selesai jika |
|---|---|---|
| 1 | Stack: core + `getman stack` | Limit terbukti di `inspect` untuk compose gaya `cpus` dan `deploy`; file repo tidak berubah; `down` tidak menyentuh stack lain |
| 2 | Stack: server + `StackView` | Atur limit, start, lihat status dan log, stop dari UI |
| 3 | Load: engine + `getman load` | Angka cocok dengan server uji yang latency-nya diketahui; rate tercapai; Ctrl+C menghasilkan laporan parsial |
| 4 | Load: server + `LoadView` | Grafik live, batalkan, riwayat, copy as command |
| 5 | Gabungan: stats container, `--stack` | Grafik resource sejajar dengan latency; throttle dan OOM tampil |
| 6 | Dokumentasi | `docs/load-testing.md`, `docs/stack.md`, `cli.md`, `security.md`, sidebar `site/build.mjs`, CHANGELOG |

## 11. Pengujian

- Unit: override (kedua gaya, `reservations`), parse output stats, threshold,
  persentil, jadwal rate.
- Integrasi load: memakai `test_server.rs`, termasuk server lambat, error, dan
  capture per user.
- Integrasi stack: butuh Podman, dijalankan hanya jika `GETMAN_TEST_PODMAN=1`.
- Bandingkan sekali dengan alat lain (k6 atau oha) terhadap service yang sama.
- Ukur batas generator di laptop ini dan tulis hasilnya di dokumentasi.

## 12. Risiko

| Risiko | Penanganan |
|---|---|
| Generator dan service berebut 8 core, tanpa `cpuset` | Sisakan CPU, tampilkan keterlambatan jadwal, sebut hasil sebagai pembanding |
| Perilaku `podman-compose` berbeda | Deteksi provider, tolak dengan pesan jelas |
| Fitur besar sulit masuk upstream | Buka issue di `fzn0x/getman` sebelum fase 1 jika ingin dikirim ke sana |
| Salah sasaran ke server orang lain | Persetujuan host, batas atas user dan durasi |

## 13. Revisi setelah evaluasi UI/UX

Evaluasi dilakukan dengan menjalankan test sungguhan di UI: server yang kadang
error, server yang mati, Stop di tengah test, reload saat test berjalan, dan dua
test sekaligus. Hasilnya dibagi jadi enam prioritas. Tiap prioritas satu commit.

### 13.1 Temuan

| # | Temuan | Bukti |
|---|---|---|
| 1 | Bukan skenario stress: hanya ramp-up lalu tahan. Tidak ada tahapan, spike, soak, ramp-down, atau titik patah | `Shape` hanya punya `vus`, `ramp_up_s`, `rate` |
| 2 | Tidak ada fail-fast: target mati dihantam penuh sampai durasi habis | 392 req/s, Failed 100%, kartu tetap "Running · 25 s left" |
| 3 | Preflight tidak ada: peringatan yang sudah diketahui sebelum mulai baru tampil setelah test berjalan; tidak ada "coba 1 iterasi" | `loadPlan` mengembalikan `warnings`, UI hanya memakai `targets` |
| 4 | Hasil tidak bisa dibandingkan: tanpa compare, baseline, label, atau alasan gagal di daftar | Daftar Past tests hanya nama folder dan ✓/✗ |
| 5 | Reload atau tutup halaman menghentikan test tanpa petunjuk | Setelah reload tampil "Ready when you are" |
| 6 | Setelan tidak ada di workspace; tidak bisa di-commit untuk tim atau CI | Hanya state tab |
| 7 | Data sudah dihitung tapi tidak tampil: `statuses`, `bytes`, `connections`, `iterations`, `missed`; jumlah user tidak digambar; tidak ada unduh laporan di UI | `LoadTotals`, `LoadPoint.vus` tidak dipakai komponen |
| 8 | Test yang berjalan tidak terlihat dari tab lain; Start tetap aktif lalu gagal dengan "a load test is already running" | Tab strip tanpa penanda |
| 9 | Realisme rendah: threshold hanya global, tanpa data file, tanpa jeda | Sudah tertulis di docs sebagai batasan |

### 13.2 Prioritas

| P | Isi | Temuan | Status |
|---|---|---|---|
| 1 | Fail-fast (berhenti otomatis saat tidak ada request yang berhasil, dan `--abort-on` dengan batas yang bisa diatur), preflight (peringatan dan host sebelum Start, "Coba 1 iterasi") | 2, 3 | Selesai |
| 2 | Grafik user, sebaran status, byte, iterasi, koneksi, iterasi terlewat; unduh laporan JSON dari UI | 7 | Selesai |
| 3 | Penanda running di tab, Start dinonaktifkan dengan tautan ke test yang berjalan, petunjuk setelah reload | 5, 8 | Selesai |
| 4 | Compare dua test, baseline, label, alasan gagal dan setelan di Past tests | 4 | Selesai |
| 5 | Tahapan (`stages`): step, spike, ramp-down; pencarian titik patah | 1 | Selesai |
| 6 | Profil load di file workspace; test tetap berjalan di server saat tab ditutup dan bisa disambung lagi | 5, 6 | Test tetap berjalan dan bisa disambung: selesai. Profil: belum |

Di luar prioritas ini dan sengaja ditunda: threshold per request, data file
(CSV), jeda antar request (temuan 9). Ketiganya mengubah model request dan perlu
rancangan sendiri.

### 13.3 Keputusan untuk P1

- Penjaga bawaan: setelah 5 detik, jika ada request yang selesai dan tidak satu
  pun berhasil, test berhenti dengan alasan "every request failed". Mati-matian
  menghantam server yang mati tidak menghasilkan angka yang berarti. Dimatikan
  dengan `--no-fail-fast`, karena test yang memang menguji penolakan (semua 4xx)
  bisa sah.
- `--abort-on <EXPR>` (boleh diulang): kondisi yang dibaca tiap detik dari titik
  per detik, memakai tata bahasa threshold (`error_rate>20%`, `p95>2s`). Test
  berhenti jika kondisi itu berlaku `--abort-for` detik berturut-turut (bawaan
  5). Detik tanpa request tidak menambah dan tidak mengulang hitungan.
- Test yang berhenti sendiri berstatus tidak lulus, exit code 1, dan `stopped`
  berisi alasannya.
- "Coba 1 iterasi" memakai mesin yang sama dengan 1 user dan 1 iterasi, tidak
  disimpan di Past tests.

