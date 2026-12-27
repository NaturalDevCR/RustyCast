# Módulo de descargas, fase 1: herramientas y cookies. Plan de implementación

> **Para agentes:** ejecutar tarea por tarea con `superpowers:subagent-driven-development` (recomendado) o `superpowers:executing-plans`. Los pasos usan casillas para el seguimiento.

**Objetivo:** un administrador instala, actualiza, revierte y desinstala yt-dlp, FFmpeg y QuickJS desde el panel, y gestiona sus cookies.

**Estado:** las revisiones cambiaron detalles del código de este documento. Vale el código del repositorio.

**Arquitectura:** el crate nuevo `rustycast-downloads` ejecuta programas, baja y verifica releases, y guarda cookies, sin conocer HTTP ni la base de datos. En `rustycast-server`, `downloads::Module` guarda el estado y ejecuta un solo trabajo a la vez en un hilo. La API y el WebSocket lo exponen al panel.

**Stack:** Rust 2024, ureq 3, zip 9, tar 0.4, lzma-rust2 0.27, rustix 1, sha2 0.11, axum 0.8, Svelte 5.

**Especificación:** [2026-12-26-downloader-module-design.md](../specs/2026-12-26-downloader-module-design.md), secciones 3, 4, 8, 9, 10, 12 y 13.

Aún no se descarga música. Eso es la fase 2.

## Restricciones globales

- No copiar ni traducir código de downtify: AGPL-3.0.
- No relajar `deploy/linux/rustycast.service`. Si una herramienta no funciona con sus restricciones, parar y consultar.
- `unsafe_code = "deny"`. CI con Rust 1.97.0, `clippy` sin avisos y `cargo deny`.
- Sin el módulo instalado no hay descargas, consultas de red ni tareas de fondo.
- Actualizar siempre es manual. La consulta diaria solo avisa.
- Las cookies nunca aparecen en respuestas, registros, auditoría o errores. Solo `youtube.com` y `soundcloud.com`. Permisos `0600`. Máximo 1 MB.
- Reserva de disco: 500 MB.
- Código, comentarios y mensajes del servidor en inglés. Cada mensaje de `ApiError` necesita su traducción en `messages.ts` o `texts.ts`, y cada acción de auditoría un texto `action.*`. Hay pruebas que lo comprueban.
- La CI normal no accede a GitHub, YouTube ni otros sitios desde las pruebas.

## Hallazgos que condicionan el plan

- Los ZIP de yt-dlp no contienen enlaces simbólicos. Rechazarlos no rompe nada. Tienen un ejecutable en la raíz y la carpeta `_internal/`, unos 95 MB descomprimidos.
- El `.tar.xz` de FFmpeg usa un diccionario de 256 MiB. Descomprimirlo dentro del servidor podría dejar sin memoria a un contenedor de 512 MB y cortar la radio. Por eso se descomprime en un proceso aparte (`rustycast unpack`), que el sistema cierra antes que a la radio.
- La API de GitHub entrega el SHA-256 de cada archivo en `digest`.
- FFmpeg se lee de `releases/tags/latest`. Su `releases/latest` devuelve a veces una compilación fechada con otros nombres de archivo (tarea 1).

## Archivos

| Archivo | Responsabilidad |
|---|---|
| `crates/rustycast-downloads/src/lib.rs` | `ToolError` y exportaciones |
| `…/src/process.rs` | Ejecutar un programa con límites y cancelación |
| `…/src/release.rs` | Leer una release y descargar un archivo verificado |
| `…/src/archive.rs` | Extraer ZIP y `tar.xz` sin salir de la carpeta |
| `…/src/tools.rs` | Versiones en disco, plataformas y rutas |
| `…/src/check.rs` | Pruebas de las herramientas |
| `…/src/cookies.rs` | Validar, filtrar, guardar y copiar cookies |
| `…/src/fake.rs`, `examples/fake-releases.rs` | Releases falsas para pruebas; solo con la feature `fake` |
| `crates/rustycast-server/src/downloads.rs` | `Module`: estado guardado y trabajos |
| `crates/rustycast-server/src/http/api/modules.rs` | Rutas |
| `web/src/pages/admin/Modules.svelte` | Página |
| `deploy/linux/check-tools.sh` | Herramientas reales con las restricciones del servicio |
| Modificados | `rustycast.service`, `ci.yml`, `config.rs`, `app.rs`, `lib.rs`, `main.rs`, `system.rs`, `events.rs`, `api/mod.rs`, `tests/server.rs`, `Admin.svelte`, `live.svelte.ts`, `texts.ts`, `messages.ts`, `web/e2e/*`, documentación |

---

## Tarea 1: comprobar las herramientas con las restricciones de systemd

Decide si la fase puede continuar.

**Archivos:** crear `deploy/linux/check-tools.sh`; modificar `deploy/linux/rustycast.service` y `.github/workflows/ci.yml`.

- [ ] **Paso 1: rama**

```bash
git switch -c feat/downloads main
git add docs/superpowers && git commit -m "docs: design and first plan of the download module"
```

- [ ] **Paso 2: proteger el servicio.** En `[Service]`, después de `LimitNOFILE=65536`:

```ini
# Without this, systemd stops the radio when the kernel ends a download that needs too much memory.
OOMPolicy=continue
```

- [ ] **Paso 3: crear `deploy/linux/check-tools.sh`** (ejecutable). Usa el archivo real del servicio y solo cambia el programa, la carpeta y el modo de inicio:

```sh
#!/bin/sh
# Runs the real yt-dlp, FFmpeg and QuickJS with the restrictions of rustycast.service.
# Needs root, systemd, curl, unzip and xz. With the argument "youtube" it also asks YouTube.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
dir=/var/lib/rustycast-probe
unit=/etc/systemd/system/rustycast-probe.service
case $(uname -m) in
  x86_64) yt=yt-dlp_linux ff=linux64 js=qjs-linux-x86_64 ;;
  aarch64) yt=yt-dlp_linux_aarch64 ff=linuxarm64 js=qjs-linux-aarch64 ;;
  *) echo "unsupported processor" >&2; exit 1 ;;
esac
tmp=$(mktemp -d)
trap 'rm -rf "$tmp" "$dir" "$unit"; systemctl daemon-reload' EXIT
gh=https://github.com
curl -fsSL -o "$tmp/yt.zip" "$gh/yt-dlp/yt-dlp/releases/latest/download/$yt.zip"
curl -fsSL -o "$tmp/ff.tar.xz" "$gh/yt-dlp/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-$ff-gpl.tar.xz"
curl -fsSL -o "$tmp/qjs" "$gh/quickjs-ng/quickjs/releases/latest/download/$js"

getent passwd rustycast >/dev/null || useradd --system --no-create-home --shell /usr/sbin/nologin rustycast
mkdir -p "$dir"
unzip -q "$tmp/yt.zip" -d "$dir/yt"
mv "$dir/yt/$yt" "$dir/yt/yt-dlp"
tar -xJf "$tmp/ff.tar.xz" -C "$dir" --strip-components=2 --wildcards '*/bin/ffmpeg' '*/bin/ffprobe'
install -m 755 "$tmp/qjs" "$dir/qjs"
cat > "$dir/probe" <<'EOF'
#!/bin/sh
set -eu
cd "$(dirname "$0")"
export HOME="$PWD"
echo "yt-dlp $(yt/yt-dlp --ignore-config --version)"
for codec in libopus libmp3lame aac libvorbis flac; do
  ./ffmpeg -nostdin -v error -y -f lavfi -i sine=duration=1 -c:a "$codec" -f matroska out.mka
done
echo "ffmpeg and ffprobe: $(./ffprobe -v error -show_entries stream=codec_name -of csv=p=0 out.mka)"
echo 'console.log(6 * 7)' > test.js
[ "$(./qjs test.js)" = 42 ] && echo "quickjs works"
if [ "${1:-}" = youtube ]; then
  start=$(date +%s)
  yt/yt-dlp --ignore-config --no-plugin-dirs --no-remote-components --no-js-runtimes \
    --js-runtimes "quickjs:$PWD/qjs" --ffmpeg-location "$PWD" --verbose --simulate \
    -f bestaudio --print 'youtube: %(acodec)s %(abr)s' -- 'https://www.youtube.com/watch?v=jNQXAC9IVRw'
  echo "seconds: $(($(date +%s) - start))"
fi
echo PROBE_OK
EOF
chmod 755 "$dir/probe"
chown -R rustycast: "$dir"
sed -e "s|^ExecStart=.*|ExecStart=$dir/probe ${1:-}|" \
  -e 's|^StateDirectory=.*|StateDirectory=rustycast-probe|' \
  -e 's|^Restart=.*|Restart=no|' \
  -e 's|^\[Service\]|[Service]\nType=oneshot|' "$here/rustycast.service" > "$unit"
systemctl daemon-reload
began=$(date '+%Y-%m-%d %H:%M:%S')
result=0
systemctl start rustycast-probe || result=$?
journalctl -u rustycast-probe --since "$began" --no-pager -o cat
[ "$result" = 0 ] && journalctl -u rustycast-probe --since "$began" -o cat | grep -q '^PROBE_OK$'
```

- [ ] **Paso 4: trabajo de CI.** Añadir a `ci.yml`. Corre solo semanalmente o a mano, porque depende de GitHub:

```yaml
  tools:
    if: github.event_name == 'schedule' || github.event_name == 'workflow_dispatch'
    strategy:
      fail-fast: false
      matrix:
        runner: [ubuntu-24.04, ubuntu-24.04-arm]
    runs-on: ${{ matrix.runner }}
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          persist-credentials: false
      - run: sudo deploy/linux/check-tools.sh
```

- [ ] **Paso 5: ejecutarlo en ARM64**, en un contenedor con systemd sobre el Mac. Pedir permiso antes: descarga unos 100 MB y usa un contenedor privilegiado.

```bash
docker run -d --name rc-probe --privileged --cgroupns=host -v /sys/fs/cgroup:/sys/fs/cgroup -v "$PWD/deploy:/deploy:ro" debian:trixie sh -c 'apt-get update -qq && apt-get install -y -qq systemd curl unzip xz-utils ca-certificates && exec /lib/systemd/systemd'
```

Cuando `docker exec rc-probe systemctl is-system-running` responda `running` o `degraded`:

```bash
docker exec rc-probe /deploy/linux/check-tools.sh youtube
```

Esperado: `quickjs works`, una línea `youtube: opus …`, `seconds: …` y `PROBE_OK`. Limpiar con `docker rm -f rc-probe`.

- [ ] **Paso 6: ejecutarlo en x86-64**, con el trabajo `tools` lanzado a mano después de subir la rama. Subirla requiere permiso del usuario.

- [ ] **Paso 7: decidir.** Anotar versiones, segundos y avisos en la sección 16 de la especificación.
  - Las herramientas fallan solo con las restricciones: identificar cuál, con `journalctl` y quitando una línea cada vez en la unidad de prueba. **Parar y consultar.**
  - YouTube responde "confirm you're not a bot": las herramientas funcionan. Repetir desde otra red.
  - QuickJS tarda más de 30 segundos: **parar y consultar** por otro motor.

- [ ] **Paso 8:** `shellcheck deploy/linux/check-tools.sh` sin avisos y commit: `ci: run yt-dlp, FFmpeg and QuickJS with the restrictions of the service`.

---

## Tarea 2: crate y ejecución de programas

**Archivos:** crear `crates/rustycast-downloads/{Cargo.toml,src/lib.rs,src/process.rs}`; modificar `Cargo.toml` (`rustycast-downloads = { path = "crates/rustycast-downloads" }` en `[workspace.dependencies]`).

**Produce:**

```rust
pub struct Limits { pub total: Duration, pub silence: Duration }
pub struct Output { pub stdout: String, pub stderr: String }
pub enum ProcessError { Start(std::io::Error), Failed { code: Option<i32>, stderr: String }, TimedOut, Cancelled }
pub type Cancelled<'a> = &'a (dyn Fn() -> bool + Sync);
pub fn command(program: &Path, home: &Path) -> Command;
pub fn run(command: Command, limits: Limits, cancelled: Cancelled, on_line: &mut dyn FnMut(&str)) -> Result<Output, ProcessError>;
```

- [ ] **Paso 1: `Cargo.toml`**

```toml
[package]
name = "rustycast-downloads"
description = "Tools and sources for downloading music in RustyCast"
version.workspace = true
edition.workspace = true
license.workspace = true
repository.workspace = true
publish = false

[features]
# Releases for tests that need no Internet.
fake = ["zip/deflate-flate2", "lzma-rust2/encoder"]

[dependencies]
jiff.workspace = true
lzma-rust2 = { version = "0.27", default-features = false, features = ["std", "xz", "optimization"] }
rustix = { version = "1", features = ["process", "fs"] }
serde.workspace = true
serde_json.workspace = true
sha2 = "0.11"
tar = { version = "0.4", default-features = false }
thiserror.workspace = true
tracing.workspace = true
ureq = "3"
utoipa.workspace = true
zip = { version = "9", default-features = false, features = ["deflate-flate2"] }
flate2 = "1"

[dev-dependencies]
rustycast-downloads = { path = ".", features = ["fake"] }
tempfile = "3"

[[example]]
name = "fake-releases"
required-features = ["fake"]

[lints]
workspace = true
```

Si `zip` sin `flate2/rust_backend` no compila, añadir `features = ["rust_backend"]` a `flate2`.

- [ ] **Paso 2: `lib.rs`**

```rust
//! Finds, installs and runs the programs that download music. Knows nothing about HTTP or the
//! database of the server.

pub mod process;

/// Why a tool could not be installed or used.
#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("the download failed: {0}")]
    Download(String),
    #[error("the downloaded file is damaged")]
    Checksum,
    #[error("the archive is not as expected: {0}")]
    Archive(String),
    #[error("the disk is full")]
    DiskFull,
    #[error("the data folder does not allow programs to run")]
    NotExecutable,
    #[error("the test failed: {0}")]
    Test(String),
    #[error("this platform is not supported")]
    Unsupported,
    #[error("cancelled")]
    Cancelled,
    #[error("{0}")]
    Io(std::io::Error),
}

impl ToolError {
    /// Stable identifier, translated in the panel.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Download(_) => "download",
            Self::Checksum => "checksum",
            Self::Archive(_) => "archive",
            Self::DiskFull => "disk_full",
            Self::NotExecutable => "not_executable",
            Self::Test(_) => "test",
            Self::Unsupported => "unsupported",
            Self::Cancelled => "cancelled",
            Self::Io(_) => "io",
        }
    }
}

impl From<std::io::Error> for ToolError {
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::StorageFull { Self::DiskFull } else { Self::Io(e) }
    }
}

impl From<process::ProcessError> for ToolError {
    fn from(e: process::ProcessError) -> Self {
        use process::ProcessError as P;
        match e {
            P::Start(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Self::NotExecutable,
            P::Start(e) => Self::Io(e),
            P::Cancelled => Self::Cancelled,
            e => Self::Test(e.to_string()),
        }
    }
}
```

- [ ] **Paso 3: pruebas en `process.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Limits =
        Limits { total: Duration::from_secs(20), silence: Duration::from_secs(20) };

    fn sh(script: &str) -> Command {
        let mut c = command(Path::new("/bin/sh"), &std::env::temp_dir());
        c.args(["-c", script]);
        c
    }

    #[test]
    fn lines_arrive_and_output_is_kept() {
        let mut lines = Vec::new();
        let out = run(sh("echo one; echo two; echo bad >&2"), LIMITS, &|| false, &mut |l| {
            lines.push(l.to_owned());
        })
        .unwrap();
        assert_eq!(lines, ["one", "two"]);
        assert_eq!((out.stdout.as_str(), out.stderr.as_str()), ("one\ntwo\n", "bad\n"));
    }

    #[test]
    fn failures_carry_the_reason() {
        let e = run(sh("echo broken >&2; exit 3"), LIMITS, &|| false, &mut |_| {}).unwrap_err();
        assert!(matches!(e, ProcessError::Failed { code: Some(3), ref stderr } if stderr == "broken\n"));
    }

    #[test]
    fn the_whole_group_ends() {
        let start = Instant::now();
        // The background process keeps the output open.
        let script = "sleep 60 & sleep 60";
        let e = run(sh(script), LIMITS, &|| start.elapsed() > Duration::from_millis(300), &mut |_| {});
        assert!(matches!(e, Err(ProcessError::Cancelled)));
        run(sh("sleep 60 & echo done"), LIMITS, &|| false, &mut |_| {}).unwrap();
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn silence_and_total_time_are_limited() {
        let short = Duration::from_millis(400);
        let quiet = Limits { silence: short, ..LIMITS };
        assert!(matches!(run(sh("sleep 60"), quiet, &|| false, &mut |_| {}), Err(ProcessError::TimedOut)));
        let brief = Limits { total: short, ..LIMITS };
        let busy = "while :; do echo x; sleep 0.05; done";
        assert!(matches!(run(sh(busy), brief, &|| false, &mut |_| {}), Err(ProcessError::TimedOut)));
    }

    #[test]
    fn the_environment_of_the_server_stays_private() {
        let out = run(sh("env"), LIMITS, &|| false, &mut |_| {}).unwrap().stdout;
        assert!(!out.contains("CARGO"), "{out}");
        assert!(out.contains("HOME="));
    }
}
```

- [ ] **Paso 4: verlas fallar:** `cargo test -p rustycast-downloads process` no compila porque falta `run`.

- [ ] **Paso 5: implementar**

```rust
//! Runs programs with limits, so that they can never hold up or outlive the server.

use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, sync_channel};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process_group, setpriority_process};

const STEP: Duration = Duration::from_millis(100);
const MAX_STDOUT: usize = 64 << 20;
const MAX_STDERR: usize = 64 << 10;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub total: Duration,
    /// Longest time without any output.
    pub silence: Duration,
}

#[derive(Debug, Default)]
pub struct Output {
    pub stdout: String,
    /// Only the end, if there is much.
    pub stderr: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ProcessError {
    #[error("cannot start: {0}")]
    Start(std::io::Error),
    #[error("{}", last_line(stderr))]
    Failed { code: Option<i32>, stderr: String },
    #[error("it took too long")]
    TimedOut,
    #[error("cancelled")]
    Cancelled,
}

fn last_line(text: &str) -> &str {
    text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("it stopped without an explanation")
}

pub type Cancelled<'a> = &'a (dyn Fn() -> bool + Sync);

/// A command that sees nothing of the environment of the server except proxies.
pub fn command(program: &Path, home: &Path) -> Command {
    let mut c = Command::new(program);
    c.env_clear().env("HOME", home).env("TMPDIR", home).env("LANG", "C.UTF-8");
    c.env("PATH", "/usr/local/bin:/usr/bin:/bin").current_dir(home);
    for name in ["http_proxy", "https_proxy", "no_proxy", "HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY"] {
        if let Some(value) = std::env::var_os(name) {
            c.env(name, value);
        }
    }
    c
}

/// Ends the program and everything that it started.
struct Group(Child);

impl Group {
    fn pid(&self) -> Option<Pid> {
        i32::try_from(self.0.id()).ok().and_then(Pid::from_raw)
    }

    fn end(&self) {
        if let Some(pid) = self.pid() {
            let _ = kill_process_group(pid, Signal::KILL);
        }
    }

    /// Music comes first. Failures do not matter: some containers forbid it.
    fn step_back(&self) {
        let _ = setpriority_process(self.pid(), 19);
        #[cfg(target_os = "linux")]
        let _ = std::fs::write(format!("/proc/{}/oom_score_adj", self.0.id()), "1000");
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        // After the end, the number may already belong to another program.
        if matches!(self.0.try_wait(), Ok(None)) {
            self.end();
            let _ = self.0.wait();
        }
    }
}

enum Line {
    Out(String),
    Err(String),
}

fn read(from: impl Read + Send + 'static, to: SyncSender<Line>, wrap: fn(String) -> Line) {
    std::thread::spawn(move || {
        let mut from = BufReader::new(from);
        let mut line = Vec::new();
        while from.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            if to.send(wrap(String::from_utf8_lossy(&line).into_owned())).is_err() {
                return;
            }
            line.clear();
        }
    });
}

fn spawn(command: &mut Command) -> Result<Child, ProcessError> {
    // Another thread that starts a program right now can hold a file open that was just written.
    for _ in 0..20 {
        match command.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => std::thread::sleep(STEP),
            other => return other.map_err(ProcessError::Start),
        }
    }
    command.spawn().map_err(ProcessError::Start)
}

/// Waits for the end. `on_line` receives each line of the standard output without its end.
pub fn run(
    mut command: Command,
    limits: Limits,
    cancelled: Cancelled,
    on_line: &mut dyn FnMut(&str),
) -> Result<Output, ProcessError> {
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
    let mut group = Group(spawn(&mut command)?);
    group.step_back();
    let (to, lines) = sync_channel(256);
    read(group.0.stdout.take().expect("piped"), to.clone(), Line::Out);
    read(group.0.stderr.take().expect("piped"), to, Line::Err);

    let start = Instant::now();
    let mut heard = start;
    let mut output = Output::default();
    let mut status = None;
    let mut open = true;
    loop {
        if open {
            match lines.recv_timeout(STEP) {
                Ok(line) => {
                    heard = Instant::now();
                    match line {
                        Line::Out(l) => {
                            on_line(l.trim_end_matches(['\r', '\n']));
                            if output.stdout.len() + l.len() <= MAX_STDOUT {
                                output.stdout.push_str(&l);
                            }
                        }
                        Line::Err(l) => {
                            output.stderr.push_str(&l);
                            while output.stderr.len() > MAX_STDERR {
                                let end = output.stderr.find('\n').map_or(output.stderr.len(), |i| i + 1);
                                output.stderr.drain(..end);
                            }
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => open = false,
            }
        } else {
            std::thread::sleep(STEP);
        }
        if status.is_none() {
            status = group.0.try_wait().map_err(ProcessError::Start)?;
            if status.is_some() {
                // Whatever it left running would keep the output open.
                group.end();
            }
        }
        match status {
            Some(s) if !open => {
                return if s.success() {
                    Ok(output)
                } else {
                    Err(ProcessError::Failed { code: s.code(), stderr: output.stderr })
                };
            }
            _ if cancelled() => return Err(ProcessError::Cancelled),
            _ if start.elapsed() > limits.total || heard.elapsed() > limits.silence => {
                return Err(ProcessError::TimedOut);
            }
            _ => {}
        }
    }
}
```

- [ ] **Paso 6:** `cargo test -p rustycast-downloads` pasa, `cargo clippy -p rustycast-downloads --all-targets -- -D warnings` limpio. Commit: `feat(downloads): run programs with limits`.

---

## Tarea 3: releases falsas, lectura y descarga verificada

**Archivos:** crear `src/release.rs`, `src/fake.rs`, `examples/fake-releases.rs`, `tests/tools.rs`; añadir a `lib.rs` `pub mod release;` y `#[cfg(feature = "fake")] #[doc(hidden)] pub mod fake;`.

**Produce:**

```rust
pub struct Asset { pub name: String, pub size: u64, pub sha256: String, pub url: String }
pub struct Release { pub version: String, pub published_at: i64, pub assets: Vec<Asset> }
/// `release` is a path like `yt-dlp/yt-dlp/releases/latest`.
pub fn latest(origin: &str, release: &str) -> Result<Release, ToolError>;
pub fn fetch(asset: &Asset, to: &Path, cancelled: Cancelled, progress: &mut dyn FnMut(u64, u64)) -> Result<(), ToolError>;
// fake
pub struct Behavior { pub yt_dlp: String, pub starts: bool, pub youtube: bool, pub corrupt: bool }
impl Fake { pub fn start(address: &str) -> Self; pub fn url(&self) -> String; pub fn set(&self, change: impl FnOnce(&mut Behavior)); pub fn requests(&self) -> usize; }
```

- [ ] **Paso 1: `fake.rs`.** Un servidor HTTP mínimo con `TcpListener` y un hilo por conexión. Rutas:
  - `GET /repos/{owner}/{repo}/releases/latest`: JSON con `tag_name`, `published_at` y `assets[]` (`name`, `size`, `digest: "sha256:…"`, `browser_download_url`). 
  - `GET /repos/yt-dlp/FFmpeg-Builds/releases/tags/latest`: lo mismo, con `tag_name` `latest`. Su `releases/latest` devuelve, como el original, una compilación fechada (`autobuild-2026-12-12-18-48`) cuyos archivos se llaman `ffmpeg-N-1-gabc-linux64-gpl.tar.xz`. Así, una prueba falla si alguien vuelve a pedir esa.
  - `GET /files/{repo}/{versión}/{nombre}`: contenido. Con `corrupt`, cambia el último byte después de calcular el `digest`.

  `published_at` sale de la versión: `2026.12.12` es `2026-12-12T00:00:00Z`. Nightly publica `2026.12.22.232701`. Archivos, con los nombres de todas las plataformas de la tarea 4:

```rust
fn yt_dlp(b: &Behavior) -> String {
    format!(
        r#"#!/bin/sh
{starts}
for a in "$@"; do
  case $a in
    --version) echo "{version}"; exit 0 ;;
    --cookies) cookies=1 ;;
    :ytwatchlater) if [ "${{cookies:-}}" = 1 ]; then exit 0; fi; echo "ERROR: login required" >&2; exit 1 ;;
    https://www.youtube.com/*) {youtube} ;;
  esac
done
exit 2
"#,
        version = b.yt_dlp,
        starts = if b.starts { "" } else { "echo 'cannot start' >&2; exit 1" },
        youtube = if b.youtube { "echo opus; exit 0" } else { "echo 'ERROR: page changed' >&2; exit 1" },
    )
}

/// The ZIP looks like the original: a program and a folder that it needs.
fn zipped(name: &str, script: &str) -> Vec<u8> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let program = SimpleFileOptions::default().unix_permissions(0o755);
    zip.start_file(name, program).unwrap();
    zip.write_all(script.as_bytes()).unwrap();
    zip.start_file("_internal/base_library.txt", SimpleFileOptions::default()).unwrap();
    zip.write_all(b"needed").unwrap();
    zip.finish().unwrap().into_inner()
}
```

  QuickJS es `#!/bin/sh\necho 42\n`. FFmpeg es un `tar.xz` hecho con `tar::Builder` y `lzma_rust2::XzWriter` con `ffmpeg-master-latest-linux64-gpl/bin/{ffmpeg,ffprobe,ffplay}` y `LICENSE.txt`. Los scripts `ffmpeg` y `ffprobe` responden `ffmpeg version fake` a `-version` y, en otro caso, escriben `x` en su último argumento.

- [ ] **Paso 2: ejemplo** para las pruebas del panel:

```rust
//! Offers releases of harmless scripts under the names of the real tools.
fn main() {
    let address = std::env::args().nth(1).unwrap_or_else(|| "127.0.0.1:8766".into());
    let fake = rustycast_downloads::fake::Fake::start(&address);
    println!("{}", fake.url());
    loop {
        std::thread::park();
    }
}
```

- [ ] **Paso 3: pruebas** en `tests/tools.rs`:

```rust
use rustycast_downloads::ToolError;
use rustycast_downloads::fake::Fake;
use rustycast_downloads::release::{fetch, latest};

#[test]
fn a_release_is_read_and_fetched() {
    let fake = Fake::start("127.0.0.1:0");
    let release = latest(&fake.url(), "yt-dlp/yt-dlp/releases/latest").unwrap();
    assert_eq!((release.version.as_str(), release.published_at), ("2026.12.12", 1_797_033_600));
    let asset = release.assets.iter().find(|a| a.name == "yt-dlp_linux.zip").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("x.zip");
    let mut last = (0, 0);
    fetch(asset, &to, &|| false, &mut |done, all| last = (done, all)).unwrap();
    assert_eq!(last, (asset.size, asset.size));
    assert_eq!(std::fs::metadata(&to).unwrap().len(), asset.size);
}

#[test]
fn builds_without_a_version_are_named_after_their_day() {
    let fake = Fake::start("127.0.0.1:0");
    let release = latest(&fake.url(), "yt-dlp/FFmpeg-Builds/releases/tags/latest").unwrap();
    assert_eq!(release.version, "2026-12-12");
    assert!(release.assets.iter().any(|a| a.name == "ffmpeg-master-latest-linux64-gpl.tar.xz"));
}

#[test]
fn damaged_and_cancelled_downloads_leave_nothing() {
    let fake = Fake::start("127.0.0.1:0");
    fake.set(|b| b.corrupt = true);
    let release = latest(&fake.url(), "yt-dlp/yt-dlp/releases/latest").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("x.zip");
    let e = fetch(&release.assets[0], &to, &|| false, &mut |_, _| {}).unwrap_err();
    assert!(matches!(e, ToolError::Checksum));
    let e = fetch(&release.assets[0], &to, &|| true, &mut |_, _| {}).unwrap_err();
    assert!(matches!(e, ToolError::Cancelled));
    assert!(!to.exists());
}
```

- [ ] **Paso 4: verlas fallar**, e implementar `release.rs`:

```rust
//! Releases on GitHub.

use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::ToolError;
use crate::process::Cancelled;

const MAX_SIZE: u64 = 400 << 20;

#[derive(Clone, Debug)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    /// In hexadecimal, lower case.
    pub sha256: String,
    pub url: String,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub published_at: i64,
    pub assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Answer {
    tag_name: String,
    published_at: jiff::Timestamp,
    assets: Vec<File>,
}

#[derive(Deserialize)]
struct File {
    name: String,
    size: u64,
    digest: Option<String>,
    browser_download_url: String,
}

fn agent(seconds: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(seconds)))
        .max_redirects(3)
        .build()
        .new_agent()
}

fn failed(e: impl std::fmt::Display) -> ToolError {
    ToolError::Download(e.to_string())
}

/// Versions become names of folders.
fn is_version(v: &str) -> bool {
    (1..=40).contains(&v.len())
        && !v.starts_with('.')
        && v.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
}

/// `release` is a path like `yt-dlp/yt-dlp/releases/latest`.
pub fn latest(origin: &str, release: &str) -> Result<Release, ToolError> {
    let url = format!("{origin}/repos/{release}");
    let mut response = agent(30)
        .get(url)
        .header("accept", "application/vnd.github+json")
        .call()
        .map_err(failed)?;
    let text = response.body_mut().with_config().limit(8 << 20).read_to_string().map_err(failed)?;
    let answer: Answer = serde_json::from_str(&text).map_err(failed)?;
    // FFmpeg replaces the same release again and again.
    let version = if answer.tag_name == "latest" {
        answer.published_at.strftime("%Y-%m-%d").to_string()
    } else {
        answer.tag_name
    };
    if !is_version(&version) {
        return Err(failed("the version has an unusual name"));
    }
    let assets = answer
        .assets
        .into_iter()
        .filter_map(|f| {
            // Without a checksum, a file cannot be trusted.
            let sha256 = f.digest?.strip_prefix("sha256:")?.to_ascii_lowercase();
            Some(Asset { name: f.name, size: f.size, sha256, url: f.browser_download_url })
        })
        .collect();
    Ok(Release { version, published_at: answer.published_at.as_second(), assets })
}

/// Downloads a file and compares it with its checksum. Leaves nothing behind if that fails.
pub fn fetch(
    asset: &Asset,
    to: &Path,
    cancelled: Cancelled,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), ToolError> {
    let result = fetch_inner(asset, to, cancelled, progress);
    if result.is_err() {
        let _ = std::fs::remove_file(to);
    }
    result
}

fn fetch_inner(
    asset: &Asset,
    to: &Path,
    cancelled: Cancelled,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), ToolError> {
    if asset.size > MAX_SIZE {
        return Err(failed("the file is too large"));
    }
    let mut response = agent(3600).get(&asset.url).call().map_err(failed)?;
    // One byte more than announced shows that something is wrong.
    let mut body = response.body_mut().as_reader().take(asset.size + 1);
    let mut file = std::fs::File::create(to)?;
    let (mut hash, mut done, mut buffer) = (Sha256::new(), 0, vec![0; 64 << 10]);
    loop {
        if cancelled() {
            return Err(ToolError::Cancelled);
        }
        let n = body.read(&mut buffer).map_err(failed)?;
        if n == 0 {
            break;
        }
        file.write_all(&buffer[..n])?;
        hash.update(&buffer[..n]);
        done += n as u64;
        progress(done, asset.size);
    }
    file.sync_all()?;
    let sum: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if done == asset.size && sum == asset.sha256 { Ok(()) } else { Err(ToolError::Checksum) }
}
```

- [ ] **Paso 5:** `cargo test -p rustycast-downloads` pasa. Commit: `feat(downloads): fetch verified releases`.

---

## Tarea 4: extraer, instalar versiones y probarlas

**Archivos:** crear `src/archive.rs`, `src/tools.rs`, `src/check.rs`; ampliar `tests/tools.rs`; añadir los tres módulos a `lib.rs`.

**Produce:**

```rust
pub fn unpack(archive: &Path, to: &Path) -> Result<(), ToolError>;              // archive

#[serde(rename_all = "snake_case")]
pub enum Tool { YtDlp, Ffmpeg, Quickjs }   // Copy, Ord, Serialize, Deserialize, ToSchema
impl Tool { pub const ALL: [Tool; 3]; pub fn name(self) -> &'static str; }
pub enum Channel { Stable, Nightly }       // Default = Stable
pub struct Toolbox { pub yt_dlp: PathBuf, pub ffmpeg: PathBuf, pub ffprobe: PathBuf, pub quickjs: PathBuf, pub home: PathBuf }
pub struct Tools;
impl Tools {
    pub fn new(root: PathBuf, origin: String, path: Option<OsString>, unpacker: Option<PathBuf>) -> Self;
    pub fn system_ffmpeg(&self) -> bool;
    pub fn needed(&self) -> Vec<Tool>;     // sin Ffmpeg si lo tiene el sistema
    pub fn latest(&self, tool: Tool, channel: Channel) -> Result<Release, ToolError>;
    pub fn install(&self, tool: Tool, release: &Release, cancelled: Cancelled, progress: &mut dyn FnMut(u64, u64)) -> Result<(), ToolError>;
    pub fn toolbox(&self, version: &dyn Fn(Tool) -> Option<String>) -> Result<Toolbox, ToolError>;
    pub fn keep(&self, tool: Tool, versions: &[&str]);
    pub fn remove(&self) -> std::io::Result<()>;
}
pub fn basic(tool: Tool, tools: &Toolbox, cancelled: Cancelled) -> Result<(), ToolError>;   // check
pub fn youtube(tools: &Toolbox, cancelled: Cancelled) -> Result<(), ToolError>;
pub fn yt_dlp(tools: &Toolbox) -> Command;
```

- [ ] **Paso 1: pruebas de extracción** en `archive.rs`. Para cada archivo peligroso, `unpack` devuelve `ToolError::Archive` y no aparece nada fuera de `to`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn zip_with(add: impl FnOnce(&mut zip::ZipWriter<std::fs::File>)) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let mut zip = zip::ZipWriter::new(std::fs::File::create(dir.path().join("a.zip")).unwrap());
        add(&mut zip);
        zip.finish().unwrap();
        dir
    }

    #[test]
    fn nothing_leaves_the_folder() {
        let o = SimpleFileOptions::default();
        for name in ["../evil", "/tmp/rustycast-evil", "a/../../evil"] {
            let dir = zip_with(|z| {
                z.start_file(name, o).unwrap();
                z.write_all(b"x").unwrap();
            });
            let e = unpack(&dir.path().join("a.zip"), &dir.path().join("out")).unwrap_err();
            assert!(matches!(e, ToolError::Archive(_)), "{name}");
            assert!(!dir.path().join("evil").exists());
        }
        let dir = zip_with(|z| z.add_symlink("link", "/etc", o).unwrap());
        assert!(unpack(&dir.path().join("a.zip"), &dir.path().join("out")).is_err());
    }

    #[test]
    fn programs_stay_programs() {
        use std::os::unix::fs::PermissionsExt;
        let dir = zip_with(|z| {
            z.start_file("tool", SimpleFileOptions::default().unix_permissions(0o4777)).unwrap();
            z.start_file("lib/data", SimpleFileOptions::default().unix_permissions(0o666)).unwrap();
        });
        let out = dir.path().join("out");
        unpack(&dir.path().join("a.zip"), &out).unwrap();
        let mode = |f: &str| out.join(f).metadata().unwrap().permissions().mode() & 0o7777;
        assert_eq!((mode("tool"), mode("lib/data")), (0o755, 0o644));
    }
}
```

- [ ] **Paso 2: `archive.rs`**

```rust
//! Unpacks tools. Only plain files, and never outside of the target folder.

use std::fs::{File, OpenOptions, create_dir_all};
use std::io::{BufReader, Read, copy};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

use crate::ToolError;

const MAX_FILES: usize = 5000;
const MAX_SIZE: u64 = 1 << 30;

fn bad(e: impl std::fmt::Display) -> ToolError {
    ToolError::Archive(e.to_string())
}

fn put(from: &mut dyn Read, to: &Path, program: bool, left: &mut u64) -> Result<(), ToolError> {
    create_dir_all(to.parent().ok_or_else(|| bad("no folder"))?)?;
    let mode = if program { 0o755 } else { 0o644 };
    let mut file = OpenOptions::new().write(true).create_new(true).mode(mode).open(to)?;
    let written = copy(&mut from.take(*left + 1), &mut file).map_err(|e| match e.kind() {
        std::io::ErrorKind::StorageFull => ToolError::DiskFull,
        _ => bad(e),
    })?;
    *left = left.checked_sub(written).ok_or_else(|| bad("too large"))?;
    Ok(())
}

pub fn unpack(archive: &Path, to: &Path) -> Result<(), ToolError> {
    create_dir_all(to)?;
    let file = BufReader::new(File::open(archive)?);
    if archive.extension().is_some_and(|e| e == "zip") { unzip(file, to) } else { untar(file, to) }
}

fn unzip(file: BufReader<File>, to: &Path) -> Result<(), ToolError> {
    let mut zip = zip::ZipArchive::new(file).map_err(bad)?;
    if zip.len() > MAX_FILES {
        return Err(bad("too many files"));
    }
    let mut left = MAX_SIZE;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(bad)?;
        let path = PathBuf::from(entry.name().map_err(bad)?.into_owned());
        if path.components().any(|c| !matches!(c, Component::Normal(_))) || entry.is_symlink() {
            return Err(bad(path.display()));
        }
        if entry.is_file() {
            let program = entry.unix_mode().is_some_and(|m| m & 0o100 != 0);
            put(&mut entry, &to.join(path), program, &mut left)?;
        }
    }
    Ok(())
}

/// Takes only `ffmpeg` and `ffprobe`. The rest is as large and is not needed.
fn untar(file: BufReader<File>, to: &Path) -> Result<(), ToolError> {
    let mut tar = tar::Archive::new(lzma_rust2::XzReader::new(file, true));
    let mut left = MAX_SIZE;
    let mut found = 0;
    for entry in tar.entries().map_err(bad)? {
        let mut entry = entry.map_err(bad)?;
        let path = entry.path().map_err(bad)?.into_owned();
        let name = ["ffmpeg", "ffprobe"].into_iter().find(|n| path.ends_with(Path::new("bin").join(n)));
        if let Some(name) = name
            && entry.header().entry_type().is_file()
        {
            put(&mut entry, &to.join(name), true, &mut left)?;
            found += 1;
        }
    }
    if found == 2 { Ok(()) } else { Err(bad("ffmpeg is missing")) }
}
```

- [ ] **Paso 3: pruebas de herramientas** en `tests/tools.rs`. El sistema de pruebas no ofrece FFmpeg porque `path` está vacío:

```rust
use rustycast_downloads::check;
use rustycast_downloads::tools::{Channel, Tool, Tools};

fn tools(fake: &Fake, dir: &std::path::Path) -> Tools {
    Tools::new(dir.join("tools"), fake.url(), Some("".into()), None)
}

#[test]
fn every_tool_is_installed_checked_and_replaced() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    let mut versions = std::collections::HashMap::new();
    // On macOS, FFmpeg has to come from the system.
    let all = if cfg!(target_os = "linux") { &Tool::ALL[..] } else { &[Tool::YtDlp, Tool::Quickjs] };
    for tool in all {
        let release = t.latest(*tool, Channel::Stable).unwrap();
        t.install(*tool, &release, &|| false, &mut |_, _| {}).unwrap();
        versions.insert(*tool, release.version);
    }
    if cfg!(target_os = "linux") {
        let set = t.toolbox(&|x| versions.get(&x).cloned()).unwrap();
        for tool in Tool::ALL {
            check::basic(tool, &set, &|| false).unwrap();
        }
        check::youtube(&set, &|| false).unwrap();
    }

    fake.set(|b| b.yt_dlp = "2026.12.20".into());
    let new = t.latest(Tool::YtDlp, Channel::Stable).unwrap();
    t.install(Tool::YtDlp, &new, &|| false, &mut |_, _| {}).unwrap();
    let folder = |v: &str| dir.path().join("tools/yt_dlp").join(v).exists();
    assert!(folder("2026.12.12") && folder("2026.12.20"));
    t.keep(Tool::YtDlp, &["2026.12.20"]);
    assert!(!folder("2026.12.12") && folder("2026.12.20"));
    t.remove().unwrap();
    assert!(!dir.path().join("tools").exists());
}

#[test]
fn a_failed_installation_leaves_nothing() {
    let fake = Fake::start("127.0.0.1:0");
    let dir = tempfile::tempdir().unwrap();
    let t = tools(&fake, dir.path());
    fake.set(|b| b.corrupt = true);
    let release = t.latest(Tool::YtDlp, Channel::Stable).unwrap();
    assert!(t.install(Tool::YtDlp, &release, &|| false, &mut |_, _| {}).is_err());
    let left = std::fs::read_dir(dir.path().join("tools/yt_dlp")).map_or(0, |d| d.count());
    assert_eq!(left, 0);
}
```

- [ ] **Paso 4: `tools.rs`.** Partes con decisiones; `Tool` y `Channel` son los enums de arriba con `#[serde(rename_all = "snake_case")]`:

```rust
/// Space that is left alone, like for uploads.
const RESERVE: u64 = 500 << 20;
/// How much larger tools become when they are unpacked, with room to spare.
const GROWTH: u64 = 6;
const UNPACK: Limits =
    Limits { total: Duration::from_secs(900), silence: Duration::from_secs(900) };

impl Tool {
    pub const ALL: [Self; 3] = [Self::YtDlp, Self::Ffmpeg, Self::Quickjs];

    pub fn name(self) -> &'static str {
        match self {
            Self::YtDlp => "yt_dlp",
            Self::Ffmpeg => "ffmpeg",
            Self::Quickjs => "quickjs",
        }
    }

    /// Where the newest release is.
    fn release(self, channel: Channel) -> &'static str {
        match (self, channel) {
            (Self::YtDlp, Channel::Stable) => "yt-dlp/yt-dlp/releases/latest",
            (Self::YtDlp, Channel::Nightly) => {
                "yt-dlp/yt-dlp-nightly-builds/releases/latest"
            }
            // Its newest release can be a build with other file names. This tag always moves along.
            (Self::Ffmpeg, _) => "yt-dlp/FFmpeg-Builds/releases/tags/latest",
            (Self::Quickjs, _) => "quickjs-ng/quickjs/releases/latest",
        }
    }

    /// Name of the file for this platform, and of the program inside.
    fn asset(self) -> Option<(&'static str, &'static str)> {
        Some(match (self, std::env::consts::OS, std::env::consts::ARCH) {
            (Self::YtDlp, "linux", "x86_64") => ("yt-dlp_linux.zip", "yt-dlp_linux"),
            (Self::YtDlp, "linux", "aarch64") => ("yt-dlp_linux_aarch64.zip", "yt-dlp_linux_aarch64"),
            (Self::YtDlp, "macos", _) => ("yt-dlp_macos.zip", "yt-dlp_macos"),
            (Self::Ffmpeg, "linux", "x86_64") => ("ffmpeg-master-latest-linux64-gpl.tar.xz", "ffmpeg"),
            (Self::Ffmpeg, "linux", "aarch64") => {
                ("ffmpeg-master-latest-linuxarm64-gpl.tar.xz", "ffmpeg")
            }
            (Self::Quickjs, "linux", "x86_64") => ("qjs-linux-x86_64", "qjs"),
            (Self::Quickjs, "linux", "aarch64") => ("qjs-linux-aarch64", "qjs"),
            (Self::Quickjs, "macos", "aarch64") => ("qjs-darwin-arm64", "qjs"),
            (Self::Quickjs, "macos", "x86_64") => ("qjs-darwin-x86_64", "qjs"),
            _ => return None,
        })
    }
}

/// FFmpeg and ffprobe in the same folder of the search path.
fn find_ffmpeg(path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|d| d.is_absolute())
        .find(|d| d.join("ffmpeg").is_file() && d.join("ffprobe").is_file())
}

impl Tools {
    /// `path` replaces the search path of the system. `unpacker` is a program that understands
    /// `unpack <archive> <folder>`; without it, archives are unpacked in this process.
    pub fn new(
        root: PathBuf,
        origin: String,
        path: Option<OsString>,
        unpacker: Option<PathBuf>,
    ) -> Self {
        let path = path.or_else(|| std::env::var_os("PATH")).unwrap_or_default();
        Self { system: find_ffmpeg(&path), root, origin, unpacker }
    }

    fn folder(&self, tool: Tool, version: &str) -> PathBuf {
        self.root.join(tool.name()).join(version)
    }

    /// The new version appears completely or not at all. The one in use is not touched.
    pub fn install(
        &self,
        tool: Tool,
        release: &Release,
        cancelled: Cancelled,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(), ToolError> {
        let (name, program) = tool.asset().ok_or(ToolError::Unsupported)?;
        let asset = release
            .assets
            .iter()
            .find(|a| a.name == name)
            .ok_or_else(|| ToolError::Download(format!("{name} is missing")))?;
        let target = self.folder(tool, &release.version);
        if target.join(program).is_file() {
            return Ok(());
        }
        // Incomplete: something deleted a part of it.
        let _ = std::fs::remove_dir_all(&target);
        // Beside the folders of the tools, so that renaming works and nothing is mistaken for one.
        let work = self.root.join("new");
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work)?;
        std::fs::create_dir_all(self.root.join(tool.name()))?;
        let result = self.build(asset, program, &work, &target, cancelled, progress);
        let _ = std::fs::remove_dir_all(&work);
        result
    }

    fn build(
        &self,
        asset: &Asset,
        program: &str,
        work: &Path,
        target: &Path,
        cancelled: Cancelled,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(), ToolError> {
        let stat = rustix::fs::statvfs(work).map_err(std::io::Error::from)?;
        if stat.f_bavail * stat.f_frsize < asset.size * GROWTH + RESERVE {
            return Err(ToolError::DiskFull);
        }
        let file = work.join(&asset.name);
        fetch(asset, &file, cancelled, progress)?;
        let out = work.join("out");
        if !asset.name.contains('.') {
            std::fs::create_dir(&out)?;
            std::fs::rename(&file, out.join(program))?;
            std::fs::set_permissions(out.join(program), Permissions::from_mode(0o755))?;
        } else if let Some(unpacker) = &self.unpacker {
            // FFmpeg needs 256 MB of memory to unpack. The kernel may end this process, not the radio.
            let mut c = command(unpacker, work);
            c.arg("unpack").arg(&file).arg(&out);
            run(c, UNPACK, cancelled, &mut |_| {}).map_err(|e| match e {
                ProcessError::Failed { code: None, .. } => {
                    ToolError::Archive("there is not enough memory to unpack it".into())
                }
                ProcessError::Failed { .. } => ToolError::Archive(e.to_string()),
                e => e.into(),
            })?;
        } else {
            unpack(&file, &out)?;
        }
        if !out.join(program).is_file() {
            return Err(ToolError::Archive(format!("{program} is missing")));
        }
        Ok(std::fs::rename(out, target)?)
    }

    /// Where the programs are. `version` tells which one of each tool to use.
    pub fn toolbox(&self, version: &dyn Fn(Tool) -> Option<String>) -> Result<Toolbox, ToolError> {
        let find = |tool: Tool, program: &str| {
            let v = version(tool).ok_or_else(|| ToolError::Test(format!("{} is missing", tool.name())))?;
            let path = self.folder(tool, &v).join(program);
            if path.is_file() {
                Ok(path)
            } else {
                Err(ToolError::Test(format!("{} is missing", tool.name())))
            }
        };
        let own = |tool: Tool| find(tool, tool.asset().ok_or(ToolError::Unsupported)?.1);
        let (ffmpeg, ffprobe) = match &self.system {
            Some(dir) => (dir.join("ffmpeg"), dir.join("ffprobe")),
            None => (find(Tool::Ffmpeg, "ffmpeg")?, find(Tool::Ffmpeg, "ffprobe")?),
        };
        let home = self.root.join("home");
        std::fs::create_dir_all(&home)?;
        Ok(Toolbox { yt_dlp: own(Tool::YtDlp)?, quickjs: own(Tool::Quickjs)?, ffmpeg, ffprobe, home })
    }
}
```

  `latest` llama a `release::latest(&self.origin, tool.release(channel))`. `needed` es `Tool::ALL` sin `Ffmpeg` cuando `self.system.is_some()`. `keep` borra las carpetas de `root/<tool>/` cuyo nombre no está en la lista. `remove` borra `root` y acepta que no exista.

- [ ] **Paso 5: `check.rs`**

```rust
//! Finds out whether tools work before they are used.

use std::process::Command;
use std::time::Duration;

use crate::ToolError;
use crate::process::{Cancelled, Limits, command, run};
use crate::tools::{Tool, Toolbox};

/// The first video of YouTube, which has always been there.
const VIDEO: &str = "https://www.youtube.com/watch?v=jNQXAC9IVRw";
const QUICK: Limits = Limits { total: Duration::from_secs(60), silence: Duration::from_secs(60) };
const ONLINE: Limits = Limits { total: Duration::from_secs(180), silence: Duration::from_secs(120) };

/// yt-dlp with everything turned off that could load foreign code or settings.
pub fn yt_dlp(tools: &Toolbox) -> Command {
    let mut c = command(&tools.yt_dlp, &tools.home);
    c.args(["--ignore-config", "--no-plugin-dirs", "--no-remote-components", "--no-js-runtimes"]);
    let mut engine = std::ffi::OsString::from("quickjs:");
    engine.push(&tools.quickjs);
    c.arg("--js-runtimes").arg(engine);
    c.arg("--ffmpeg-location").arg(tools.ffmpeg.parent().unwrap_or(&tools.home));
    c.args(["--no-cache-dir", "--no-progress", "--socket-timeout", "30"]);
    c
}

pub fn basic(tool: Tool, tools: &Toolbox, cancelled: Cancelled) -> Result<(), ToolError> {
    let quick = |c: Command| run(c, QUICK, cancelled, &mut |_| {});
    match tool {
        Tool::YtDlp => {
            let mut c = yt_dlp(tools);
            c.arg("--version");
            if quick(c)?.stdout.trim().is_empty() {
                return Err(ToolError::Test("yt-dlp does not tell its version".into()));
            }
        }
        Tool::Ffmpeg => {
            let mut c = command(&tools.ffprobe, &tools.home);
            c.arg("-version");
            quick(c)?;
            let out = tools.home.join("tone.opus");
            let mut c = command(&tools.ffmpeg, &tools.home);
            c.args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "sine=duration=1"]);
            c.args(["-c:a", "libopus"]).arg(&out);
            let done = quick(c);
            let size = std::fs::metadata(&out).map_or(0, |m| m.len());
            let _ = std::fs::remove_file(&out);
            done?;
            if size == 0 {
                return Err(ToolError::Test("FFmpeg does not convert audio".into()));
            }
        }
        Tool::Quickjs => {
            let script = tools.home.join("test.js");
            std::fs::write(&script, "console.log(6 * 7)")?;
            let mut c = command(&tools.quickjs, &tools.home);
            c.arg(&script);
            let done = quick(c);
            let _ = std::fs::remove_file(&script);
            if done?.stdout.trim() != "42" {
                return Err(ToolError::Test("QuickJS does not calculate correctly".into()));
            }
        }
    }
    Ok(())
}

/// Reads the formats of a video. Can also fail because of the address of this server.
pub fn youtube(tools: &Toolbox, cancelled: Cancelled) -> Result<(), ToolError> {
    let mut c = yt_dlp(tools);
    c.args(["--simulate", "-f", "bestaudio", "--print", "%(acodec)s", "--", VIDEO]);
    let out = run(c, ONLINE, cancelled, &mut |_| {})?;
    if out.stdout.trim().is_empty() {
        return Err(ToolError::Test("YouTube offers no audio".into()));
    }
    Ok(())
}
```

- [ ] **Paso 6:** pruebas y `clippy` en verde. En macOS, repetir en Linux:

```bash
docker run --rm -v "$PWD:/src:ro" -v rc-target:/target -e CARGO_TARGET_DIR=/target -w /src rust:1-trixie cargo test --locked -p rustycast-downloads
```

- [ ] **Paso 7:** commit `feat(downloads): install, check and replace tools`.

---

## Tarea 5: cookies

**Archivos:** crear `src/cookies.rs`; añadir `pub mod cookies;`.

**Produce:**

```rust
pub enum Site { Youtube, Soundcloud }      // snake_case, Copy, ToSchema
pub struct SiteCookies { pub site: Site, pub logged_in: bool, pub expires_at: Option<i64> }
pub enum CookieError { TooLarge, Format, Empty }
pub struct Cookies { /* path */ }
impl Cookies {
    pub fn new(path: PathBuf) -> Self;
    pub fn save(&self, text: &str) -> Result<Vec<SiteCookies>, CookieFailure>; // CookieFailure: Invalid(CookieError) | Io(io::Error)
    pub fn sites(&self) -> Vec<SiteCookies>;   // vacío si no hay archivo
    pub fn remove(&self) -> std::io::Result<()>;
    pub fn copy_for(&self, site: Site, dir: &Path) -> std::io::Result<Option<CookieCopy>>;
}
impl CookieCopy { pub fn path(&self) -> &Path; pub fn keep(self) -> std::io::Result<bool>; }  // Drop borra la copia
```

- [ ] **Paso 1: pruebas**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const FILE: &str = "# Netscape HTTP Cookie File\n\
        .youtube.com\tTRUE\t/\tTRUE\t4000000000\tLOGIN_INFO\tsecret-yt\n\
        #HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t0\tYSC\tsession\n\
        .google.com\tTRUE\t/\tTRUE\t4000000000\tSID\tsecret-google\n\
        .notyoutube.com\tTRUE\t/\tTRUE\t4000000000\tA\tother\n\
        soundcloud.com\tFALSE\t/\tTRUE\t4000000000\toauth_token\tsecret-sc\n";

    fn store() -> (tempfile::TempDir, Cookies) {
        let dir = tempfile::tempdir().unwrap();
        let cookies = Cookies::new(dir.path().join("cookies.txt"));
        (dir, cookies)
    }

    #[test]
    fn only_known_sites_are_kept_and_only_the_owner_can_read_them() {
        let (dir, c) = store();
        let sites = c.save(&FILE.replace('\n', "\r\n")).unwrap();
        assert_eq!(sites.len(), 2);
        assert!(sites.iter().all(|s| s.logged_in));
        assert_eq!(sites[0].expires_at, Some(4_000_000_000));
        let path = dir.path().join("cookies.txt");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("secret-yt") && text.contains("#HttpOnly_.youtube.com"));
        assert!(!text.contains("secret-google") && !text.contains("other"));
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn other_files_are_refused_and_change_nothing() {
        let (_dir, c) = store();
        c.save(FILE).unwrap();
        for bad in ["", "{\"cookies\": []}", "Cookie: a=b", ".youtube.com TRUE / TRUE 0 a b"] {
            assert!(matches!(c.save(bad), Err(CookieFailure::Invalid(_))), "{bad}");
        }
        let google = ".google.com\tTRUE\t/\tTRUE\t0\tSID\tx\n";
        assert!(matches!(c.save(google), Err(CookieFailure::Invalid(CookieError::Empty))));
        assert!(matches!(c.save(&"x".repeat(MAX_SIZE + 1)), Err(CookieFailure::Invalid(CookieError::TooLarge))));
        assert_eq!(c.sites().len(), 2);
    }

    #[test]
    fn a_copy_holds_one_site_and_renews_it() {
        let (dir, c) = store();
        c.save(FILE).unwrap();
        let copy = c.copy_for(Site::Youtube, dir.path()).unwrap().unwrap();
        let text = std::fs::read_to_string(copy.path()).unwrap();
        assert!(text.contains("secret-yt") && !text.contains("secret-sc"));
        std::fs::write(copy.path(), text.replace("secret-yt", "renewed")).unwrap();
        let path = copy.path().to_owned();
        assert!(copy.keep().unwrap());
        assert!(!path.exists());
        let all = std::fs::read_to_string(dir.path().join("cookies.txt")).unwrap();
        assert!(all.contains("renewed") && all.contains("secret-sc"));
    }

    #[test]
    fn new_cookies_are_not_replaced_by_an_old_copy() {
        let (dir, c) = store();
        c.save(FILE).unwrap();
        let copy = c.copy_for(Site::Youtube, dir.path()).unwrap().unwrap();
        c.save(&FILE.replace("secret-yt", "uploaded")).unwrap();
        assert!(!copy.keep().unwrap());
        assert!(std::fs::read_to_string(dir.path().join("cookies.txt")).unwrap().contains("uploaded"));
    }
}
```

- [ ] **Paso 2: verlas fallar e implementar.** Reglas:
  - Una línea útil tiene 7 campos separados por tabulador, tras quitar `\r` y el prefijo `#HttpOnly_`, que se conserva al guardar. Campo 2 y 4: `TRUE` o `FALSE`. Campo 5: entero, también con decimales, o vacío, que se lee como `0`. Se ignoran líneas vacías y otras que empiecen por `#`. Cualquier otra línea es `CookieError::Format`.
  - Un dominio pertenece a un sitio si, sin el punto inicial y en minúsculas, es igual al del sitio o termina en `.` más el del sitio.
  - `logged_in` y `expires_at` salen de la cookie de sesión: `LOGIN_INFO` en YouTube, `oauth_token` en SoundCloud. En YouTube solo cuenta `LOGIN_INFO`: YouTube la borra al terminar la sesión y deja las demás, y yt-dlp juzga por ella. Caducidad `0` es `None`. Una sesión caducada cuenta como `logged_in: false`.
  - El archivo se escribe en `cookies.txt.new` con `create_new` y modo `0600`, `sync_all` y `rename`. Empieza por `# Netscape HTTP Cookie File`, que yt-dlp exige.
  - `Cookies` tiene un `Mutex<()>` que protege guardar y conservar. `CookieCopy` guarda el SHA-256 del archivo original. `keep` compara, reemplaza solo las líneas de ese sitio y devuelve `false` si el original cambió, si la copia ya no es válida o si perdió la sesión.
  - Las copias se llaman `cookies-<16 hex aleatorios>.txt`, con `create_new` y modo `0600`. Para el azar, leer 8 bytes de `/dev/urandom`. `Drop` borra la copia.
  - Un dominio solo tiene letras, cifras, `.`, `-` y `_`. Con otros caracteres, la línea se rechaza si termina como un sitio conocido, y se ignora si no.
  - `keep` exige que la copia empiece por la cabecera y termine en salto de línea, y solo se llama si yt-dlp terminó por sí mismo.
  - Todo uso de yt-dlp con `--cookies` pasa sus errores por `check::failed_with_cookies`, que quita los mensajes que podrían citar una cookie.
  - Ningún error contiene texto del archivo. `Cookies` y `CookieCopy` no derivan `Debug`.

- [ ] **Paso 3: probar cookies de YouTube**, en `check.rs`:

```rust
/// Whether YouTube accepts the cookies: only somebody who is logged in has this list.
pub fn youtube_login(tools: &Toolbox, cookies: &CookieCopy, cancelled: Cancelled) -> Result<(), ToolError> {
    let mut c = yt_dlp(tools);
    c.arg("--cookies").arg(cookies.path());
    c.args(["--flat-playlist", "--playlist-items", "1", "--simulate", "--", ":ytwatchlater"]);
    run(c, ONLINE, cancelled, &mut |_| {}).map_err(failed_with_cookies)?;
    Ok(())
}
```

- [ ] **Paso 4:** pruebas en verde. Commit: `feat(downloads): keep cookies private`.

---

## Tarea 6: estado del módulo y trabajos

**Archivos:** crear `crates/rustycast-server/src/downloads.rs`; modificar `Cargo.toml` (dependencia `rustycast-downloads.workspace = true`; en dev, la misma con `features = ["fake"]`), `config.rs`, `app.rs`, `lib.rs`, `main.rs`, `system.rs`, `http/events.rs`.

**Consume:** `Tools`, `Tool`, `Channel`, `Toolbox`, `check::*`, `Cookies`.

**Produce:**

```rust
pub struct Module;
impl Module {
    pub fn new(config: &Config, store: &Store) -> Result<Self, StoreError>;
    pub fn status(&self) -> ModuleStatus;
    pub fn ready(&self) -> ApiResult<Toolbox>;   // 409 module_not_installed
    pub fn cookies(&self) -> &Cookies;
}
pub fn start(app: &Arc<App>, job: Job) -> ApiResult<()>;  // 409 si ya hay un trabajo
pub fn recover(app: &Arc<App>);
pub fn daily(app: &App);
pub enum Job { Install, Uninstall, Update(Tool), Check, TestCookies }
```

- [ ] **Paso 1: configuración.** `Config` recibe `pub releases: String`, solo desde `RUSTYCAST_RELEASES_URL`, por defecto `https://api.github.com`, y `modules_dir()` = `data_dir/modules`. Ampliar la prueba existente con ese valor por defecto.

- [ ] **Paso 2: subcomando oculto** en `main.rs`, atendido antes de abrir la base de datos, igual que `Openapi`:

```rust
    /// Used by the server itself, so that large archives do not take its memory.
    #[command(hide = true)]
    Unpack { archive: PathBuf, folder: PathBuf },
```

  Llama a `rustycast_downloads::archive::unpack`. `main` pasa `std::env::current_exe().ok()` a `App` mediante `Config::unpacker: Option<PathBuf>`, que es `None` en `Config::load`. Las pruebas del servidor extraen en el propio proceso.

- [ ] **Paso 3: tipos** en `downloads.rs`:

```rust
/// What the database remembers.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    installed: bool,
    channel: Channel,
    tools: BTreeMap<Tool, StoredTool>,
    checked_at: Option<i64>,
    /// Why YouTube did not answer at the last test.
    youtube: Option<String>,
    cookies: Option<StoredCookies>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct StoredTool {
    active: Version,
    previous: Option<Version>,
    /// Installed, but YouTube did not work with it.
    waiting: Option<Version>,
    latest: Option<Version>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Version {
    pub name: String,
    pub published_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModuleState { NotInstalled, Installing, Ready, Broken, Removing }

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ModuleStatus {
    pub state: ModuleState,
    /// What is being done right now.
    pub work: Option<Work>,
    /// Why the last attempt failed.
    pub problem: Option<Problem>,
    pub channel: Channel,
    pub tools: Vec<ToolStatus>,
    pub checked_at: Option<i64>,
    /// Why YouTube did not answer at the last test. This can have to do with the address.
    pub youtube: Option<String>,
    /// FFmpeg belongs to the system and is not updated here.
    pub system_ffmpeg: bool,
    pub cookies: CookieStatus,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ToolStatus {
    pub tool: Tool,
    pub active: Version,
    pub previous: Option<Version>,
    pub waiting: Option<Version>,
    /// Set if there is something newer.
    pub update: Option<Version>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Work { pub tool: Option<Tool>, pub done: u64, pub total: u64 }

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Problem { pub code: &'static str, pub message: String }
```

  `CookieStatus { uploaded_at: Option<i64>, sites: Vec<SiteCookies>, youtube: CookieState }`, con `CookieState { Untested, Accepted, Rejected }`.

- [ ] **Paso 4: prueba unitaria de avisos**

```rust
#[test]
fn only_news_that_matter_are_announced() {
    let v = |name: &str, day: i64| Version { name: name.into(), published_at: day * 86_400 };
    let news = |tool, a: &Version, l: &Version| is_news(tool, a, l);
    assert!(news(Tool::YtDlp, &v("1", 0), &v("2", 1)));
    assert!(!news(Tool::YtDlp, &v("2", 1), &v("2", 1)));
    // Another channel can be older.
    assert!(!news(Tool::YtDlp, &v("2", 5), &v("1", 1)));
    assert!(!news(Tool::Ffmpeg, &v("a", 0), &v("b", 90)));
    assert!(news(Tool::Ffmpeg, &v("a", 0), &v("b", 91)));
}
```

- [ ] **Paso 5: implementar los trabajos.** Un solo trabajo a la vez, en un hilo `rc-module` que se cancela con `app.is_stopping()`:

```rust
pub fn start(app: &Arc<App>, job: Job) -> ApiResult<()> {
    let module = &app.downloads;
    {
        let mut state = lock(&module.state);
        if state.job.is_some() {
            return Err(ApiError::new(StatusCode::CONFLICT, "module_busy", "the module is busy"));
        }
        if !matches!(job, Job::Install) && !state.stored.installed {
            return Err(not_installed());
        }
        state.job = Some(job);
        state.work = None;
        state.problem = None;
    }
    announce(app);
    let owner = app.clone();
    let thread = std::thread::Builder::new().name("rc-module".into()).spawn(move || {
        let app = owner;
        let work = std::panic::AssertUnwindSafe(|| perform(&app, job));
        let result = std::panic::catch_unwind(work)
            .unwrap_or_else(|_| Err(ToolError::Test("internal error, see the server log".into())));
        {
            let mut state = lock(&app.downloads.state);
            state.job = None;
            state.work = None;
            if let Err(e) = result {
                tracing::warn!(?job, "module: {e}");
                state.problem = Some(Problem { code: e.code(), message: e.to_string() });
            }
        }
        announce(&app);
    });
    if let Err(e) = thread {
        lock(&module.state).job = None;
        return Err(ApiError::internal(e));
    }
    Ok(())
}
```

  Qué hace cada trabajo:

| Trabajo | Pasos |
|---|---|
| `Install` | Si repara, borrar antes con `keep(tool, &[])` las herramientas cuyo `basic` falla. Para cada `tools.needed()`: `latest`, `install`, y `basic` de todas al final. `youtube` solo rellena `stored.youtube`. Después `installed = true` y guardar. Si falla y no estaba instalado, `tools.remove()`. Si estaba (`Broken`), conservar lo que haya |
| `Update(tool)` | `latest` e `install`. Si el nombre es el activo, terminar. Montar un `Toolbox` con la versión nueva de esa herramienta y las activas del resto. `basic`: si falla, borrar la nueva y devolver el error. `youtube`, salvo para FFmpeg: si falla, guardar en `waiting`, rellenar `problem` y no activar. Si pasa, `activate` |
| `Check` | `latest` de cada herramienta propia, guardar `latest` y `checked_at` |
| `TestCookies` | `copy_for(Youtube, home)`, `youtube_login`. Correcto: `Accepted` y `keep()`. `ToolError::Test`: `Rejected`. Otros errores no cambian el estado |
| `Uninstall` | Borrar cookies, `tools.remove()`, borrar la clave guardada y dejar `Stored::default()` |

```rust
/// The version before stays, to be able to return to it. Older ones go.
fn activate(module: &Module, store: &Store, tool: Tool, new: Version) -> Result<(), StoreError> {
    let mut state = lock(&module.state);
    let Some(t) = state.stored.tools.get_mut(&tool) else { return Err(StoreError::NotFound) };
    if t.active != new {
        t.previous = Some(std::mem::replace(&mut t.active, new));
    }
    t.waiting = None;
    let keep = [Some(t.active.name.clone()), t.previous.as_ref().map(|v| v.name.clone())];
    store.set_setting(KEY, &state.stored)?;
    let keep: Vec<&str> = keep.iter().flatten().map(String::as_str).collect();
    module.tools.keep(tool, &keep);
    Ok(())
}

fn is_news(tool: Tool, active: &Version, latest: &Version) -> bool {
    // FFmpeg is built almost every day.
    let wait = if tool == Tool::Ffmpeg { 90 * 86_400 } else { 0 };
    latest.name != active.name && latest.published_at - active.published_at > wait
}
```

  `rollback(app, tool)` intercambia `active` y `previous` y guarda. `accept(app, tool)` activa `waiting`. Ambas son inmediatas y responden `404` si no hay versión.

  `work` se actualiza en cada bloque descargado, pero `announce` se llama como máximo cada 500 ms.

  `status()` deduce el estado: `Installing` con trabajo `Install`, `Removing` con `Uninstall`, `NotInstalled` si no está instalado, `Broken` si `toolbox()` falla o si `recover` lo marcó, y `Ready` en otro caso.

- [ ] **Paso 6: integrar**
  - `App` recibe `pub downloads: downloads::Module`, creado en `App::new`.
  - `Event::Module { module: Box<ModuleStatus> }`. En `visible`: `Event::Module { .. } => auth.role == Role::Admin`. `Hello` no cambia: la página pide el estado al abrir y después de reconectar.
  - `lib.rs::start` llama a `downloads::recover(app)`, que no hace nada sin módulo. Con módulo, ejecuta `basic` de cada herramienta en un hilo y marca `Broken` si falla.
  - `system.rs::tidy_up` llama a `downloads::daily(app)`: sin módulo vuelve enseguida; con módulo, si `checked_at` tiene más de 24 horas y no hay trabajo, inicia `Check`. Un fallo de red solo se registra: no deja `problem`. `daily` necesita `&Arc<App>`, así que `tidy_up` cambia su parámetro a `&Arc<App>`.

- [ ] **Paso 7:** `cargo test -p rustycast-server` y `clippy` en verde. Commit: `feat(server): install and update the download module`.

---

## Tarea 7: API

**Archivos:** crear `http/api/modules.rs`; modificar `http/api/mod.rs` (`mod modules;` y `.merge(modules::routes())`), `tests/server.rs`, `web/openapi.json`, `web/src/lib/schema.d.ts`, `web/src/lib/{texts,messages}.ts`.

| Ruta | Respuesta | Auditoría |
|---|---|---|
| `GET /modules/downloader` | `200 ModuleStatus` | |
| `POST /modules/downloader` | `202` | `module.install` |
| `DELETE /modules/downloader` | `202` | `module.uninstall` |
| `PATCH /modules/downloader` `{ "channel": "nightly" }` | `200 ModuleStatus` | `module.settings` |
| `POST /modules/downloader/check` | `202` | |
| `POST /modules/downloader/tools/{tool}/update` | `202` | `module.update` |
| `POST /modules/downloader/tools/{tool}/activate` | `200 ModuleStatus` | `module.activate` |
| `POST /modules/downloader/tools/{tool}/rollback` | `200 ModuleStatus` | `module.rollback` |
| `PUT /modules/downloader/cookies` (`text/plain`) | `200 ModuleStatus` | `cookies.set` |
| `DELETE /modules/downloader/cookies` | `200 ModuleStatus` | `cookies.delete` |
| `POST /modules/downloader/cookies/test` | `202` | |

Todas exigen `Role::Admin`. Las cookies van dentro de `ModuleStatus`, así que no hace falta un `GET` propio. `activate`, `rollback`, `PATCH` y las cookies responden `409 module_busy` durante un trabajo.

- [ ] **Paso 1: prueba de integración** en `tests/server.rs`. `Server::open` pasa a llamar a `Server::open_with(dir, |_| {})`, que permite cambiar `Config`. Necesita FFmpeg en el sistema, como otras pruebas:

```rust
#[test]
fn the_download_module_is_installed_updated_and_removed() {
    let fake = rustycast_downloads::fake::Fake::start("127.0.0.1:0");
    let origin = fake.url();
    let dir = tempfile::tempdir().unwrap();
    let s = Server::open_with(dir, |c| c.releases = origin.clone());
    let admin = s.admin();
    const M: &str = "/modules/downloader";
    let get = || s.api(&admin, "GET", M, Value::Null).ok();
    let idle = |what: &str| {
        s.wait(what, || !matches!(get()["state"].as_str(), Some("installing" | "removing")) && get()["busy"] == false);
        get()
    };
    let yt = |v: &Value| v["tools"].as_array().unwrap().iter().find(|t| t["tool"] == "yt_dlp").unwrap().clone();
    let post = |path: &str| s.api(&admin, "POST", &format!("{M}{path}"), Value::Null);

    // Nothing happens without the module.
    assert_eq!(get()["state"], "not_installed");
    for path in ["/check", "/cookies/test", "/tools/yt_dlp/update"] {
        assert_eq!(post(path).code(), (409, "module_not_installed".into()), "{path}");
    }
    let cookies = ".youtube.com\tTRUE\t/\tTRUE\t4000000000\tLOGIN_INFO\ttop-secret\n";
    let put = |text: &str| s.call(&admin, "PUT", &format!("/api/v1{M}/cookies"), text);
    assert_eq!(put(cookies).code(), (409, "module_not_installed".into()));
    assert_eq!(fake.requests(), 0);
    assert!(!s.dir.path().join("modules").exists());

    // Only administrators.
    let manager = json!({ "name": "Mia", "password": PASSWORD, "role": "manager", "stations": null });
    s.api(&admin, "POST", "/users", manager).ok();
    let login = json!({ "name": "Mia", "password": PASSWORD });
    let mia = s.session(&s.api(&Client::default(), "POST", "/login", login));
    for (method, path) in [("GET", ""), ("POST", ""), ("DELETE", ""), ("DELETE", "/cookies")] {
        assert_eq!(s.api(&mia, method, &format!("{M}{path}"), Value::Null).status, 403, "{method} {path}");
    }

    // A damaged download leaves nothing behind.
    fake.set(|b| b.corrupt = true);
    assert_eq!(post("").status, 202);
    let status = idle("the failed installation");
    assert_eq!((&status["state"], &status["problem"]["code"]), (&json!("not_installed"), &json!("checksum")));
    assert!(!s.dir.path().join("modules/downloader/tools").exists());

    // YouTube is no reason to refuse the installation.
    fake.set(|b| (b.corrupt, b.youtube) = (false, false));
    post("").ok();
    let status = idle("the installation");
    assert_eq!((&status["state"], &status["problem"]), (&json!("ready"), &Value::Null));
    assert!(status["youtube"].as_str().unwrap().contains("page changed"));

    // An update that YouTube refuses waits for a decision.
    fake.set(|b| b.yt_dlp = "2026.12.20".into());
    post("/check").ok();
    assert_eq!(yt(&idle("the check"))["update"]["name"], "2026.12.20");
    post("/tools/yt_dlp/update").ok();
    let status = idle("the refused update");
    assert_eq!(yt(&status)["active"]["name"], "2026.12.12");
    assert_eq!(yt(&status)["waiting"]["name"], "2026.12.20");
    let status = post("/tools/yt_dlp/activate").ok();
    assert_eq!(yt(&status)["active"]["name"], "2026.12.20");
    let status = post("/tools/yt_dlp/rollback").ok();
    assert_eq!(yt(&status)["active"]["name"], "2026.12.12");
    assert_eq!(post("/tools/quickjs/rollback").status, 404);

    // A version that does not even start is never offered.
    fake.set(|b| (b.yt_dlp, b.starts) = ("2026.12.21".into(), false));
    post("/tools/yt_dlp/update").ok();
    let status = idle("the broken update");
    assert_eq!((&status["problem"]["code"], &yt(&status)["waiting"]), (&json!("test"), &Value::Null));

    // Cookies stay on the server.
    assert_eq!(put("not a cookie file").code(), (422, "cookies_format".into()));
    let answer = put(cookies);
    assert!(!String::from_utf8_lossy(&answer.body).contains("top-secret"));
    assert_eq!(answer.ok()["cookies"]["sites"][0]["logged_in"], true);
    post("/cookies/test").ok();
    assert_eq!(idle("the test of the cookies")["cookies"]["youtube"], "accepted");
    let log = s.api(&admin, "GET", "/audit", Value::Null).ok().to_string();
    assert!(log.contains("cookies.set") && !log.contains("top-secret"));

    // Restoring a backup on another computer brings no tools.
    std::fs::remove_dir_all(s.dir.path().join("modules/downloader/tools/yt_dlp")).unwrap();
    assert_eq!(get()["state"], "broken");
    fake.set(|b| (b.starts, b.youtube) = (true, true));
    post("").ok();
    assert_eq!(idle("the repair")["state"], "ready");

    s.api(&admin, "DELETE", M, Value::Null).ok();
    assert_eq!(idle("the removal")["state"], "not_installed");
    assert!(!s.dir.path().join("modules/downloader").exists());
    s.shut_down();
}
```

  La prueba usa `status["busy"]`. Añadir `pub busy: bool` a `ModuleStatus`, verdadero mientras hay cualquier trabajo, también `Check` y `TestCookies`.

- [ ] **Paso 2: verla fallar** con `404`:

```bash
cargo test -p rustycast-server the_download_module
```

- [ ] **Paso 3: implementar las rutas** con el patrón de `admin.rs`:

```rust
/// Install the module, or repair it. The progress arrives as events.
#[utoipa::path(post, path = "/modules/downloader", tag = "modules",
    responses((status = ACCEPTED, body = ModuleStatus)))]
async fn install(State(app): State<Arc<App>>, auth: Auth) -> ApiResult<(StatusCode, Json<ModuleStatus>)> {
    begin(app, auth, Job::Install, "module.install").await
}

async fn begin(
    app: Arc<App>,
    auth: Auth,
    job: Job,
    action: &'static str,
) -> ApiResult<(StatusCode, Json<ModuleStatus>)> {
    auth.need(Role::Admin)?;
    let status = app
        .blocking(move |a| {
            downloads::start(a, job)?;
            auth.audit(a, action, job.detail());
            ApiResult::Ok(a.downloads.status())
        })
        .await?;
    Ok((StatusCode::ACCEPTED, Json(status)))
}

/// Replace the cookies with a file in Netscape format.
#[utoipa::path(put, path = "/modules/downloader/cookies", tag = "modules",
    request_body(content = String, content_type = "text/plain"),
    responses((status = OK, body = ModuleStatus)))]
async fn set_cookies(
    State(app): State<Arc<App>>,
    auth: Auth,
    text: String,
) -> ApiResult<Json<ModuleStatus>> {
    auth.need(Role::Admin)?;
    app.blocking(move |a| {
        downloads::set_cookies(a, &text)?;
        // Never the contents.
        auth.audit(a, "cookies.set", "");
        ApiResult::Ok(Json(a.downloads.status()))
    })
    .await
}
```

  `job.detail()` es el nombre de la herramienta en `Update`, y vacío en el resto. `check` y `cookies/test` llaman a `start` sin auditoría. La prueba `messages.test.ts` solo encuentra acciones escritas como texto en `audit(...)`: para `begin`, ampliar su lista de patrones con ``/\bbegin\([^"]*?"([a-z_.]+)"/g``.

  Códigos nuevos: `module_not_installed` (409), `module_busy` (409), `cookies_format`, `cookies_empty` y `cookies_too_large` (422).

- [ ] **Paso 4: verla pasar**, regenerar la API con `pnpm run api && pnpm exec prettier --write openapi.json src/lib/schema.d.ts` en `web`, y añadir textos:

```ts
  'error.module_not_installed': ['The module is not installed', 'El módulo no está instalado'],
  'error.module_busy': [
    'Something is still being done. Try again in a moment.',
    'Todavía hay algo en curso. Prueba de nuevo en un momento.',
  ],
  'error.cookies_format': [
    'This is not a cookie file in Netscape format',
    'No es un archivo de cookies en formato Netscape',
  ],
  'error.cookies_empty': [
    'There are no cookies of YouTube or SoundCloud in this file',
    'Este archivo no contiene cookies de YouTube ni SoundCloud',
  ],
  'error.cookies_too_large': ['The file is larger than 1 MB', 'El archivo ocupa más de 1 MB'],
  'action.module.install': ['Install downloader', 'Instalar descargador'],
  'action.module.uninstall': ['Remove downloader', 'Desinstalar descargador'],
  'action.module.settings': ['Change downloader', 'Cambiar descargador'],
  'action.module.update': ['Update tool', 'Actualizar herramienta'],
  'action.module.activate': ['Use new version', 'Usar versión nueva'],
  'action.module.rollback': ['Return to the version before', 'Volver a la versión anterior'],
  'action.cookies.set': ['Replace cookies', 'Reemplazar cookies'],
  'action.cookies.delete': ['Delete cookies', 'Eliminar cookies'],
```

- [ ] **Paso 5:** `cargo test --workspace` y `pnpm run test` en verde. Commit: `feat(api): manage the download module`.

---

## Tarea 8: panel

**Archivos:** crear `web/src/pages/admin/Modules.svelte`; modificar `Admin.svelte` (`modules: Modules` después de `server`), `live.svelte.ts`, `texts.ts`, `web/e2e/server.ts`, `web/e2e/smoke.spec.ts`, `web/playwright.config.ts`, `ci.yml`.

- [ ] **Paso 1: `live.svelte.ts`.** `module = $state.raw<S['ModuleStatus'] | null>(null)`, el caso `'module': this.module = e.module`, y un contador `connections` que sube con cada `hello`, para volver a leer el estado tras una reconexión.

- [ ] **Paso 2: prueba de extremo a extremo.** `server.ts` inicia antes las releases falsas y pasa `RUSTYCAST_RELEASES_URL: 'http://127.0.0.1:8766'`:

```ts
const releases = spawn(
  'cargo',
  ['run', '-q', '-p', 'rustycast-downloads', '--features', 'fake', '--example', 'fake-releases'],
  { stdio: 'inherit', cwd: new URL('../..', import.meta.url).pathname },
)
```

  Se cierra junto con el servidor. `playwright.config.ts` recibe `timeout: 180_000` en `webServer`. En `ci.yml`, antes de `End-to-end`: `cargo build --locked -p rustycast-downloads --features fake --example fake-releases`.

```ts
test('the download module is installed, gets cookies and is removed', async () => {
  await go('Administration')
  await go('Modules')
  await button('Install').click()
  await page.getByRole('dialog').getByRole('button', { name: 'Install' }).click()
  await expect(page.getByText('2026.12.12').first()).toBeVisible({ timeout: 30_000 })

  await page.getByLabel('Content of cookies.txt').fill('nonsense')
  await button('Save cookies').click()
  await expect(page.getByText('not a cookie file in Netscape format')).toBeVisible()
  problems.length = 0 // The browser reports the refused request.
  const line = ['.youtube.com', 'TRUE', '/', 'TRUE', '4000000000', 'LOGIN_INFO', 'x'].join('\t')
  await page.getByLabel('Content of cookies.txt').fill(line)
  await button('Save cookies').click()
  await button('Test cookies').click()
  await expect(page.getByText('YouTube accepts them')).toBeVisible()

  await button('Remove module').click()
  await page.getByRole('dialog').getByRole('button', { name: 'Remove module' }).click()
  await expect(button('Install')).toBeVisible({ timeout: 15_000 })
})
```

- [ ] **Paso 3: `Modules.svelte`**, con los componentes existentes (`Check`, `Field`, `ask`, `attempt`):

```svelte
<script lang="ts">
  import { api, ok, send, type S } from '../../lib/api'
  import { bytes, dateTime } from '../../lib/format'
  import { t } from '../../lib/i18n.svelte'
  import { live } from '../../lib/live.svelte'
  import { attempt } from '../../lib/toast.svelte'
  import { ask } from '../../ui/ask.svelte'
  import Field from '../../ui/Field.svelte'

  const PATH = '/api/v1/modules/downloader'
  const NAMES: Record<S['Tool'], string> = {
    yt_dlp: 'yt-dlp',
    ffmpeg: 'FFmpeg',
    quickjs: 'QuickJS',
  }
  let text = $state('')
  const m = $derived(live.module)

  $effect(() => {
    void live.connections
    attempt(async () => (live.module = await ok(api.GET(PATH))))
  })

  /** Every answer contains the new state. */
  const act = (method: string, path: string, done?: string, body?: BodyInit) =>
    attempt(async () => {
      live.module = await send<S['ModuleStatus']>(method, PATH + path, body)
    }, done)

  async function install() {
    const size = m?.system_ffmpeg ? 40 : 100
    if (m?.state === 'broken' || (await ask(t('module.install_ask', { n: size }), t('module.install'))))
      await act('POST', '')
  }
  async function remove() {
    if (await ask(t('module.remove_ask'), t('module.remove'))) await act('DELETE', '')
  }
  async function saveCookies() {
    if (await act('PUT', '/cookies', t('saved'), text)) text = ''
  }
  const channel = (value: string) =>
    attempt(async () => {
      const body = { channel: value as S['Channel'] }
      live.module = await ok(api.PATCH(PATH, { body }))
    }, t('saved'))
</script>

{#if m}
  <section class="panel grid gap-4 p-4">
    <div class="flex flex-wrap items-start justify-between gap-3">
      <div>
        <h2>{t('module.downloader')}</h2>
        <p class="hint max-w-prose">{t('module.help')}</p>
      </div>
      {#if m.state === 'not_installed' || m.state === 'broken'}
        <button class="btn btn-primary" onclick={install} disabled={m.busy}>
          {t(m.state === 'broken' ? 'module.repair' : 'module.install')}
        </button>
      {/if}
    </div>
    {#if m.state === 'broken'}<p role="alert">{t('module.broken')}</p>{/if}
    {#if m.busy}
      <p role="status" class="num">
        {t('module.working')}
        {#if m.work?.tool}{NAMES[m.work.tool]}{/if}
        {#if m.work?.total}{bytes(m.work.done)} / {bytes(m.work.total)}{/if}
      </p>
    {/if}
    {#if m.problem}
      <details role="alert">
        <summary>{t(`module.problem.${m.problem.code}` as 'module.problem.test')}</summary>
        <p class="hint break-words">{m.problem.message}</p>
      </details>
    {/if}
  </section>

  {#if m.state === 'ready'}
    <section class="panel">
      {#each m.tools as x (x.tool)}
        <div class="flex flex-wrap items-center gap-3 border-b border-line px-4 py-2">
          <span class="min-w-24 font-medium">{NAMES[x.tool]}</span>
          <span class="num grow">{x.active.name}</span>
          {#if x.update}<span class="tag">{t('module.new', { version: x.update.name })}</span>{/if}
          {#if x.waiting}
            <button class="btn" disabled={m.busy} onclick={() => act('POST', `/tools/${x.tool}/activate`)}>
              {t('module.activate', { version: x.waiting.name })}
            </button>
          {/if}
          {#if x.previous}
            <button class="btn" disabled={m.busy} onclick={() => act('POST', `/tools/${x.tool}/rollback`)}>
              {t('module.rollback', { version: x.previous.name })}
            </button>
          {/if}
          <button
            class="btn"
            disabled={m.busy}
            aria-label="{t('module.update')}: {NAMES[x.tool]}"
            onclick={() => act('POST', `/tools/${x.tool}/update`)}>{t('module.update')}</button
          >
        </div>
      {/each}
      {#if m.system_ffmpeg}<p class="hint px-4 py-2">{t('module.system_ffmpeg')}</p>{/if}
      <div class="flex flex-wrap items-end gap-3 p-4">
        <Field label={t('module.channel')} hint={t('module.channel.help')}>
          <select class="input" value={m.channel} disabled={m.busy}
            onchange={(e) => channel(e.currentTarget.value)}>
            <option value="stable">{t('module.channel.stable')}</option>
            <option value="nightly">{t('module.channel.nightly')}</option>
          </select>
        </Field>
        <button class="btn" disabled={m.busy} onclick={() => act('POST', '/check')}>
          {t('module.check')}
        </button>
        {#if m.checked_at}<span class="hint">{t('module.checked', { time: dateTime(m.checked_at) })}</span>{/if}
      </div>
      {#if m.youtube}
        <details class="px-4 pb-4">
          <summary>{t('module.youtube')}</summary>
          <p class="hint break-words">{m.youtube}</p>
        </details>
      {/if}
    </section>

    <section class="panel grid gap-3 p-4">
      <h2>Cookies</h2>
      <p class="hint max-w-prose">{t('cookies.help')}</p>
      <p class="max-w-prose" role="note">{t('cookies.risk')}</p>
      {#each m.cookies.sites as s (s.site)}
        <p>
          {s.site === 'youtube' ? 'YouTube' : 'SoundCloud'}:
          {t(s.logged_in ? 'cookies.session' : 'cookies.no_session')}
          {#if s.expires_at}{t('cookies.until', { time: dateTime(s.expires_at) })}{/if}
          {#if s.site === 'youtube'}{t(`cookies.${m.cookies.youtube}`)}{/if}
        </p>
      {/each}
      <Field label={t('cookies.file')}>
        <input class="input" type="file" accept=".txt,text/plain"
          onchange={async (e) => (text = (await e.currentTarget.files?.[0]?.text()) ?? '')} />
      </Field>
      <Field label={t('cookies.content')}>
        <textarea class="input" rows="4" bind:value={text} autocomplete="off" spellcheck="false"></textarea>
      </Field>
      <div class="flex flex-wrap gap-2">
        <button class="btn btn-primary" disabled={!text || m.busy} onclick={saveCookies}>{t('cookies.save')}</button>
        {#if m.cookies.uploaded_at}
          <button class="btn" disabled={m.busy} onclick={() => act('POST', '/cookies/test')}>{t('cookies.test')}</button>
          <button class="btn" disabled={m.busy} onclick={() => act('DELETE', '/cookies')}>{t('cookies.delete')}</button>
        {/if}
      </div>
    </section>
  {/if}
  {#if m.state === 'ready' || m.state === 'broken'}
    <button class="btn btn-bad justify-self-start" onclick={remove} disabled={m.busy}>{t('module.remove')}</button>
  {/if}
{/if}
```

- [ ] **Paso 4: textos** en `texts.ts`:

```ts
  'admin.modules': ['Modules', 'Módulos'],
  'module.downloader': ['Downloader', 'Descargador'],
  'module.help': [
    'Downloads music into your library with yt-dlp. For now, this page installs its tools.',
    'Descarga música a tu biblioteca con yt-dlp. Por ahora, esta página instala sus herramientas.',
  ],
  'module.install': ['Install', 'Instalar'],
  'module.install_ask': [
    'Download yt-dlp, QuickJS and, if it is missing, FFmpeg from GitHub? That is about {n} MB. You are responsible for the rights to the music and the terms of each service.',
    '¿Descargar yt-dlp, QuickJS y, si falta, FFmpeg desde GitHub? Son unos {n} MB. Tú respondes de los derechos de la música y de las condiciones de cada servicio.',
  ],
  'module.repair': ['Repair', 'Reparar'],
  'module.broken': ['Some tools are missing or do not start.', 'Faltan herramientas o no arrancan.'],
  'module.working': ['Working…', 'En curso…'],
  'module.remove': ['Remove module', 'Desinstalar módulo'],
  'module.remove_ask': [
    'Remove the tools and the cookies? Your music stays.',
    '¿Eliminar las herramientas y las cookies? Tu música se conserva.',
  ],
  'module.update': ['Update', 'Actualizar'],
  'module.new': ['New: {version}', 'Nueva: {version}'],
  'module.activate': ['Use {version} anyway', 'Usar {version} de todas formas'],
  'module.rollback': ['Return to {version}', 'Volver a {version}'],
  'module.system_ffmpeg': [
    'FFmpeg comes from the system and is updated with it.',
    'FFmpeg es el del sistema y se actualiza con él.',
  ],
  'module.channel': ['Versions of yt-dlp', 'Versiones de yt-dlp'],
  'module.channel.help': [
    'Nightly versions repair YouTube sooner but are tested less.',
    'Las versiones nocturnas arreglan YouTube antes, pero están menos probadas.',
  ],
  'module.channel.stable': ['Stable', 'Estables'],
  'module.channel.nightly': ['Nightly', 'Nocturnas'],
  'module.check': ['Look for new versions', 'Buscar versiones nuevas'],
  'module.checked': ['Checked {time}', 'Comprobado: {time}'],
  'module.youtube': [
    'YouTube did not answer at the last test. Cookies or another version can help.',
    'YouTube no respondió en la última prueba. Pueden ayudar las cookies u otra versión.',
  ],
  'module.problem.download': ['The download failed', 'Falló la descarga'],
  'module.problem.checksum': ['The downloaded file is damaged', 'El archivo descargado está dañado'],
  'module.problem.archive': ['The file could not be unpacked', 'No se pudo descomprimir el archivo'],
  'module.problem.disk_full': ['There is too little disk space', 'Falta espacio en disco'],
  'module.problem.not_executable': [
    'The data folder does not allow programs to run (noexec)',
    'La carpeta de datos no permite ejecutar programas (noexec)',
  ],
  'module.problem.test': [
    'The test failed. The version from before is still in use.',
    'La prueba falló. Se sigue usando la versión anterior.',
  ],
  'module.problem.unsupported': [
    'There are no tools for this platform',
    'No hay herramientas para esta plataforma',
  ],
  'module.problem.cancelled': ['Interrupted', 'Interrumpido'],
  'module.problem.io': ['The files could not be written', 'No se pudieron escribir los archivos'],
  'cookies.help': [
    'Help with videos that need an account, and when YouTube takes the server for a robot. Export a file in Netscape format from a private window, then close that window without logging out. Only cookies of YouTube and SoundCloud are kept.',
    'Sirven para vídeos que exigen una cuenta y cuando YouTube toma al servidor por un robot. Exporta un archivo en formato Netscape desde una ventana privada y ciérrala sin cerrar la sesión. Solo se guardan cookies de YouTube y SoundCloud.',
  ],
  'cookies.risk': [
    'YouTube can block the account, temporarily or forever. Use a separate one.',
    'YouTube puede bloquear la cuenta, temporal o permanentemente. Usa una secundaria.',
  ],
  'cookies.session': ['with a session', 'con sesión'],
  'cookies.no_session': ['without a session', 'sin sesión'],
  'cookies.until': ['until {time}.', 'hasta {time}.'],
  'cookies.untested': ['Not tested yet.', 'Sin probar.'],
  'cookies.accepted': ['YouTube accepts them.', 'YouTube las acepta.'],
  'cookies.rejected': ['YouTube rejects them.', 'YouTube las rechaza.'],
  'cookies.file': ['File cookies.txt', 'Archivo cookies.txt'],
  'cookies.content': ['Content of cookies.txt', 'Contenido de cookies.txt'],
  'cookies.save': ['Save cookies', 'Guardar cookies'],
  'cookies.test': ['Test cookies', 'Probar cookies'],
  'cookies.delete': ['Delete cookies', 'Eliminar cookies'],
```

- [ ] **Paso 5: distintivo.** En `Admin.svelte`, `live.module?.tools.some((x) => x.update)` añade un `<span class="tag">1</span>` con texto accesible a la pestaña **Módulos**. `Admin.svelte` lee el estado una vez al abrirse, para que aparezca sin entrar en la pestaña.

- [ ] **Paso 6: verificar**

```bash
cd web && pnpm run lint && pnpm run check && pnpm run test && pnpm run build && cargo build -p rustycast-server && pnpm run e2e
```

  Revisar la página en el navegador: 375 px y escritorio, claro y oscuro, inglés y español, y solo con teclado.

- [ ] **Paso 7:** commit `feat(web): install the download module in the panel`.

---

## Tarea 9: documentación y prueba real

- [ ] **Paso 1: documentación.** Crear `docs/downloads.md` (qué instala, requisitos, actualizar y volver atrás, cookies y su riesgo, `noexec`, qué no entra en los respaldos, derechos y condiciones de los servicios). Enlazarla en README e instalación. En `docs/development.md`: el crate, `RUSTYCAST_RELEASES_URL` y la prohibición de copiar código de downtify. En `THIRD-PARTY.md`: yt-dlp (Unlicense, con componentes de otras licencias), QuickJS-ng (MIT) y FFmpeg (GPL) se descargan de sus autores y no forman parte de RustyCast.

- [ ] **Paso 2: licencias.** `deploy/notices.sh` y `cargo deny check`. `lzma-rust2` es Apache-2.0, ya permitida.

- [ ] **Paso 3: Linux real.** Con permiso del usuario, instalar la rama en un contenedor o máquina con systemd y 512 MB de memoria, con una estación sonando:
  - Instalar el módulo desde el panel. La transmisión no se corta: grabar 5 minutos con FFmpeg y buscar silencios con `silencedetect`.
  - Anotar la memoria máxima de `rustycast unpack` y de yt-dlp. Si FFmpeg no se puede descomprimir con 512 MB, comprobar que el error lo explica y que la radio sigue. Documentar el mínimo.
  - `systemctl show rustycast -p OOMPolicy` devuelve `continue`.
  - Actualizar, volver atrás, reiniciar durante una instalación y desinstalar.

- [ ] **Paso 4: Docker real.** Lo mismo con la imagen normal y con la de FFmpeg. Recrear el contenedor conserva el módulo.

- [ ] **Paso 5: cookies reales.** El usuario las carga en el panel. Comprobar **Probar cookies** con una sesión válida y después de cerrarla. Si `:ytwatchlater` no distingue los dos casos, cambiar la prueba antes de terminar.

- [ ] **Paso 6: cierre**

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo deny check
```

  Commit `docs: the download module`. Usar `superpowers:finishing-a-development-branch` y escribir el plan de la fase 2 con lo aprendido.

**Termina cuando** un administrador gestiona las herramientas desde el panel en Linux y Docker, y las tareas 1 y 9 tienen sus resultados anotados.
