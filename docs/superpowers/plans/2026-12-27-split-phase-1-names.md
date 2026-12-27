# Dividir y renombrar, entrega 1 (nombres): plan de implementación

> **Para quien lo ejecute:** SUB-SKILL OBLIGATORIA: superpowers:executing-plans, o superpowers:subagent-driven-development si el usuario pide subagentes. Los pasos usan casillas (`- [ ]`).

**Objetivo:** dar nombre a los archivos con un formato como `{n} - {artist} - {title}`: varios a la vez en la biblioteca, en las descargas y en las vigilancias. Y corregir título y artista antes de descargar.

**Arquitectura:** una función pura, `naming::Pattern` en `rustycast-downloads`, calcula todos los nombres. El servidor la usa para renombrar archivos (`library::rename_tracks`) y para importar descargas. El panel nunca calcula nombres: pide la vista previa con `dry_run`.

**Tecnología:** Rust 1.97, axum, rusqlite, utoipa. Svelte 5, Vitest, Playwright.

**Especificación:** [2026-12-27-split-and-rename-design.md](../specs/2026-12-27-split-and-rename-design.md), secciones 7, 8, 9, 10, 12 y 13.

## Restricciones globales

- Sin formato elegido, las descargas dan los mismos nombres que hoy: `{artist} - {title}`.
- La extensión nunca cambia. Un nombre ocupado recibe ` (2)`. Nada se sobrescribe.
- Un formato tiene hasta 200 caracteres y contiene al menos `{n}` o `{title}`. Una pieza desconocida o una `/` es un error `422`.
- `{n}` lleva ceros según el mayor número de la serie, con al menos dos cifras.
- Las vigilancias no admiten `{n}`.
- Todo texto del panel, en inglés y español. Toda explicación del servidor, traducida en `web/src/lib/messages.ts`: una prueba lo comprueba.
- `unsafe_code = "deny"`. Las pruebas no consultan YouTube ni GitHub.
- Los commits terminan con `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`.
- **Migración:** aquí se llama `v6.sql`. El diseño de tempo y tonalidad quiere el mismo número. Antes de integrar, si `main` ya tiene `v6.sql`, esta pasa al siguiente número libre.

## Archivos

| Archivo | Cambio |
|---|---|
| `crates/rustycast-downloads/src/naming.rs` | Nuevo. Formatos de nombre |
| `crates/rustycast-server/src/library/files.rs` | Renombrar varios, sin sobrescribir |
| `crates/rustycast-server/src/http/api/library.rs` | `POST /tracks/names` |
| `crates/rustycast-store/src/v6.sql` | Nuevo. Columna `download.names` |
| `crates/rustycast-store/src/downloads.rs`, `watches.rs`, `db.rs` | Formato en las opciones, posición, nombres a mano |
| `crates/rustycast-server/src/downloads/{preview,watch,song,import}.rs` | Validar y aplicar |
| `web/src/lib/names.ts`, `web/src/ui/NamePattern.svelte` | Nuevos. Campo con botones para las piezas |
| `web/src/pages/RenameTracks.svelte` | Nuevo. Diálogo con vista previa |
| `web/src/pages/Library.svelte`, `web/src/pages/downloads/{Options,WatchDialog,Found,Row}.svelte` | Uso de lo anterior |
| `docs/library.md`, `docs/downloads.md` | Explicación |

---

### Tarea 0: Espacio de trabajo

Otro trabajo usa el checkout principal, así que este va en su propio worktree (superpowers:using-git-worktrees).

- [ ] **Paso 1: Crear el worktree y llevar allí la especificación y el plan**

```bash
cd ~/Dev/RustyCast
git worktree add .claude/worktrees/names -b feat/names main
mv docs/superpowers/specs/2026-12-27-split-and-rename-design.md .claude/worktrees/names/docs/superpowers/specs/
mv docs/superpowers/plans/2026-12-27-split-phase-1-names.md .claude/worktrees/names/docs/superpowers/plans/
```

No tocar `2026-12-27-tempo-and-key-design.md`: es de otro trabajo. El enlace a él en la especificación funcionará cuando ese trabajo se integre.

- [ ] **Paso 2: Comprobar el punto de partida**

```bash
cd ~/Dev/RustyCast/.claude/worktrees/names/web && pnpm install --frozen-lockfile && pnpm run build
cd .. && cargo test --workspace
```

Esperado: todo pasa. Si algo falla aquí, parar y decirlo antes de cambiar nada.

- [ ] **Paso 3: Commit**

```bash
git add docs/superpowers && git commit -m "docs: design of splitting recordings and naming files"
```

---

### Tarea 1: Formatos de nombre

**Archivos:**
- Crear: `crates/rustycast-downloads/src/naming.rs`
- Modificar: `crates/rustycast-downloads/src/lib.rs` (lista de módulos)

**Interfaces:**
- Produce: `naming::USUAL: &str`; `naming::Names { artist: &str, title: &str, album: &str, year: Option<i32> }`; `naming::PatternError { TooLong, Slash, Unknown(String), Same }`; `Pattern::new(&str) -> Result<Pattern, PatternError>`; `Pattern::or_usual(&str) -> Pattern`; `Pattern::is_numbered(&self) -> bool`; `Pattern::name(&self, &Names, number: usize, last: usize) -> String`, sin extensión y sin limpiar.

- [ ] **Paso 1: Escribir las pruebas.** Añadir `pub mod naming;` a `lib.rs`, entre `memory` y `process`, y crear `naming.rs` solo con el módulo `tests` del paso 3.

- [ ] **Paso 2: Ver que fallan**

```bash
cargo test -p rustycast-downloads naming
```

Esperado: no compila, `cannot find type Names in this scope`.

- [ ] **Paso 3: Implementar.** Contenido completo de `naming.rs`:

```rust
//! Names of files made from what is known about a song, for example `{n} - {artist} - {title}`.

/// How files are named if nobody wants something else.
pub const USUAL: &str = "{artist} - {title}";
/// In characters.
pub const LONGEST: usize = 200;

/// What a name can be made of.
#[derive(Clone, Copy, Debug, Default)]
pub struct Names<'a> {
    pub artist: &'a str,
    pub title: &'a str,
    pub album: &'a str,
    pub year: Option<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Piece {
    Number,
    Artist,
    Title,
    Album,
    Year,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Text(String),
    Piece(Piece),
    /// What is in brackets, with them.
    Group(char, Vec<Part>, char),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatternError {
    TooLong,
    /// Files stay in their folder.
    Slash,
    /// There is no such piece.
    Unknown(String),
    /// All names would be the same.
    Same,
}

/// A checked format of names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pattern(Vec<Part>);

/// Where the bracket ends that was open before `text`. Others of its kind can be inside.
fn end(text: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in text.char_indices() {
        if c == close {
            if depth == 0 {
                return Some(i);
            }
            depth -= 1;
        } else if c == open {
            depth += 1;
        }
    }
    None
}

fn parse(mut rest: &str) -> Result<Vec<Part>, PatternError> {
    let mut parts = Vec::new();
    let mut text = String::new();
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        let close = match c {
            '{' => '}',
            '(' => ')',
            '[' => ']',
            _ => c,
        };
        let end = if close == c { None } else { end(after, c, close) };
        let Some(end) = end else {
            if c == '{' {
                return Err(PatternError::Unknown(rest.to_owned()));
            }
            text.push(c);
            rest = after;
            continue;
        };
        let inside = &after[..end];
        rest = &after[end + close.len_utf8()..];
        let part = if c == '{' {
            Part::Piece(match inside {
                "n" => Piece::Number,
                "artist" => Piece::Artist,
                "title" => Piece::Title,
                "album" => Piece::Album,
                "year" => Piece::Year,
                _ => return Err(PatternError::Unknown(format!("{{{inside}}}"))),
            })
        } else {
            let parts = parse(inside)?;
            if !has(&parts, &|_| true) {
                // Like `(Live)`, which is always there.
                text.push(c);
                text.push_str(inside);
                text.push(close);
                continue;
            }
            Part::Group(c, parts, close)
        };
        if !text.is_empty() {
            parts.push(Part::Text(std::mem::take(&mut text)));
        }
        parts.push(part);
    }
    if !text.is_empty() {
        parts.push(Part::Text(text));
    }
    Ok(parts)
}

fn has(parts: &[Part], wanted: &dyn Fn(Piece) -> bool) -> bool {
    parts.iter().any(|part| match part {
        Part::Text(_) => false,
        Part::Piece(piece) => wanted(*piece),
        Part::Group(_, parts, _) => has(parts, wanted),
    })
}

/// `None` if all pieces are empty.
fn write(parts: &[Part], value: &dyn Fn(Piece) -> String) -> Option<String> {
    let is_text = |part: &Part| matches!(part, Part::Text(_));
    let last = parts.iter().rposition(|part| !is_text(part));
    // The second part of each: whether it is only text between pieces.
    let mut out: Vec<(String, bool)> = Vec::new();
    // The text that comes next belongs to something empty.
    let mut skip = false;
    for (i, part) in parts.iter().enumerate() {
        let made = match part {
            Part::Text(text) => {
                if !std::mem::take(&mut skip) {
                    out.push((text.clone(), true));
                }
                continue;
            }
            Part::Piece(piece) => Some(value(*piece)).filter(|text| !text.trim().is_empty()),
            Part::Group(open, parts, close) => {
                write(parts, value).map(|text| format!("{open}{text}{close}"))
            }
        };
        skip = false;
        if let Some(text) = made {
            out.push((text, false));
            continue;
        }
        // Of the texts on both sides of something empty, only one stays: usually the one before.
        let before = out.last().filter(|(_, between)| *between).map(|(text, _)| text.trim());
        let blank = before == Some("") && matches!(part, Part::Group(..));
        if Some(i) == last || blank && parts.get(i + 1).is_some_and(is_text) {
            if before.is_some() {
                out.pop();
            }
        } else {
            skip = before.is_some() || out.is_empty();
        }
    }
    let any = out.iter().any(|(_, between)| !between);
    any.then(|| out.into_iter().map(|(text, _)| text).collect())
}

impl Pattern {
    pub fn new(text: &str) -> Result<Self, PatternError> {
        if text.chars().count() > LONGEST {
            return Err(PatternError::TooLong);
        }
        if text.contains('/') {
            return Err(PatternError::Slash);
        }
        let parts = parse(text)?;
        if !has(&parts, &|piece| matches!(piece, Piece::Number | Piece::Title)) {
            return Err(PatternError::Same);
        }
        Ok(Self(parts))
    }

    /// For one that was checked before it was saved.
    pub fn or_usual(text: &str) -> Self {
        Self::new(text).or_else(|_| Self::new(USUAL)).expect("the usual one is good")
    }

    /// Whether the place of a song matters.
    pub fn is_numbered(&self) -> bool {
        has(&self.0, &|piece| piece == Piece::Number)
    }

    /// The name of a file without its extension, for number `number` of those up to `last`. It can
    /// contain what is not allowed in names, and be empty.
    pub fn name(&self, names: &Names, number: usize, last: usize) -> String {
        let width = last.max(number).to_string().len().max(2);
        let value = |piece| match piece {
            Piece::Number => format!("{number:0width$}"),
            Piece::Artist => names.artist.to_owned(),
            Piece::Title => names.title.to_owned(),
            Piece::Album => names.album.to_owned(),
            Piece::Year => names.year.map(|year| year.to_string()).unwrap_or_default(),
        };
        write(&self.0, &value).unwrap_or_default().trim().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_pieces_leave_no_trace() {
        let all = Names { artist: "Band", title: "Song", album: "Hits", year: Some(1999) };
        let bare = Names { title: "Song", ..Names::default() };
        for (pattern, full, short) in [
            (USUAL, "Band - Song", "Song"),
            ("{n} - {artist} - {title}", "07 - Band - Song", "07 - Song"),
            ("{title} - {artist}", "Song - Band", "Song"),
            ("{title} ({year})", "Song (1999)", "Song"),
            ("({year}) {title}", "(1999) Song", "Song"),
            ("{title} ({year}) - {artist}", "Song (1999) - Band", "Song"),
            ("{title} - {album} ({year})", "Song - Hits (1999)", "Song"),
            ("{title} [{album}, {year}]", "Song [Hits, 1999]", "Song"),
            ("{n} {title} (Live)", "07 Song (Live)", "07 Song (Live)"),
            ("{n}. {title} :(", "07. Song :(", "07. Song :("),
            ("Radio {artist} {title}", "Radio Band Song", "Radio Song"),
            ("{n} {artist} - {title}", "07 Band - Song", "07 Song"),
            ("{n} {artist} {title}", "07 Band Song", "07 Song"),
            ("({year}) - {title}", "(1999) - Song", "Song"),
            ("{n} - ({year}) - {title}", "07 - (1999) - Song", "07 - Song"),
            ("{n} ({year}) {title}", "07 (1999) Song", "07 Song"),
            ("{n} ({year}){title}", "07 (1999)Song", "07 Song"),
            ("{title}{artist} - {n}", "SongBand - 07", "Song - 07"),
            ("{title} - {artist}{album}", "Song - BandHits", "Song"),
            ("{title} ({album} (deluxe))", "Song (Hits (deluxe))", "Song"),
            ("{title} ({album} ({year}))", "Song (Hits (1999))", "Song"),
            ("{title} - {artist} (Live)", "Song - Band (Live)", "Song (Live)"),
            ("{title} - {artist} mix", "Song - Band mix", "Song mix"),
        ] {
            let pattern = Pattern::new(pattern).unwrap();
            assert_eq!(pattern.name(&all, 7, 12), full, "{pattern:?}");
            assert_eq!(pattern.name(&bare, 7, 12), short, "{pattern:?}");
        }
        let year = Names { title: "Song", year: Some(1999), ..Names::default() };
        let pattern = Pattern::new("{title} [{album}, {year}]").unwrap();
        assert_eq!(pattern.name(&year, 1, 1), "Song [1999]");
        let band = Names { artist: "Band", title: "Song", ..Names::default() };
        for (pattern, name) in [
            ("{title} ({year}) - {artist}", "Song - Band"),
            ("{title} - ({year}) - {artist}", "Song - Band"),
            ("{artist} {album} - {title}", "Band Song"),
        ] {
            assert_eq!(Pattern::new(pattern).unwrap().name(&band, 1, 1), name);
        }
        // As they always were, also with two spaces.
        let odd = Names { artist: "A  B", title: "C  D", ..Names::default() };
        assert_eq!(Pattern::or_usual("").name(&odd, 1, 1), "A  B - C  D");
        assert_eq!(Pattern::or_usual("{title}").name(&Names::default(), 1, 1), "");
    }

    #[test]
    fn numbers_have_the_same_width() {
        let pattern = Pattern::new("{n}").unwrap();
        for (number, last, name) in [(1, 9, "01"), (7, 100, "007"), (100, 100, "100"), (5, 1, "05")]
        {
            assert_eq!(pattern.name(&Names::default(), number, last), name);
        }
        assert!(pattern.is_numbered());
        assert!(Pattern::new("{title} ({n})").unwrap().is_numbered());
        assert!(!Pattern::or_usual(USUAL).is_numbered());
    }

    #[test]
    fn strange_formats_are_refused() {
        let unknown = |text: &str| Err(PatternError::Unknown(text.into()));
        assert_eq!(Pattern::new("{title} {bpm}"), unknown("{bpm}"));
        assert_eq!(Pattern::new("{title} {n:02}"), unknown("{n:02}"));
        assert_eq!(Pattern::new("{title} {n"), unknown("{n"));
        assert_eq!(Pattern::new("{artist}/{title}"), Err(PatternError::Slash));
        assert_eq!(Pattern::new("{artist}"), Err(PatternError::Same));
        assert_eq!(Pattern::new(""), Err(PatternError::Same));
        assert_eq!(Pattern::new(&format!("{{title}}{}", "ñ".repeat(193))).err(), None);
        let long = format!("{{title}}{}", "ñ".repeat(194));
        assert_eq!(Pattern::new(&long), Err(PatternError::TooLong));
    }
}
```

- [ ] **Paso 4: Ver que pasan**

```bash
cargo test -p rustycast-downloads naming && cargo clippy -p rustycast-downloads --all-targets -- -D warnings
```

Esperado: `3 passed`, sin avisos.

- [ ] **Paso 5: Commit**

```bash
git add crates/rustycast-downloads && git commit -m "feat(downloads): names of files made from a format"
```

---

### Tarea 2: Renombrar varios archivos, en el servidor

**Archivos:**
- Modificar: `crates/rustycast-server/src/library/files.rs` (`free_name`, `rename_track`)
- Modificar: `crates/rustycast-server/src/http/api/library.rs`
- Modificar: `web/src/lib/messages.ts`, `web/openapi.json`, `web/src/lib/schema.d.ts`
- Probar: `crates/rustycast-server/tests/server.rs`

**Interfaces:**
- Consume: `naming::{Pattern, PatternError, Names}` de la tarea 1.
- Produce: `library::pattern(&str) -> ApiResult<Pattern>`; `library::rename_tracks(&App, &[i64], &Pattern, first: usize, dry_run: bool) -> ApiResult<Vec<NewName>>`; `NewName { track: i64, from: String, to: String, problem: Option<String> }`; `POST /api/v1/tracks/names` con `{ tracks, pattern, first = 1, dry_run = false }`, que devuelve `NewName[]` en el orden recibido.

- [ ] **Paso 1: Escribir la prueba** en `tests/server.rs`, después de `uploads_continue_and_files_are_managed`:

```rust
#[test]
fn many_files_are_renamed_at_once() {
    let s = Server::new();
    let admin = s.admin();
    s.wait("the library", || {
        let stats = s.api(&admin, "GET", "/library", Value::Null).ok();
        stats["tracks"] == 6 && stats["pending"] == 0
    });
    let songs = s.dir.path().join("media/Songs");
    let list = s.api(&admin, "GET", "/tracks?sort=title", Value::Null).ok();
    let ids: Vec<Value> =
        list["tracks"].as_array().unwrap().iter().map(|t| t["id"].clone()).collect();
    let rename = |tracks: &[Value], pattern: &str, dry_run: bool| {
        let body = json!({ "tracks": tracks, "pattern": pattern, "first": 9, "dry_run": dry_run });
        s.api(&admin, "POST", "/tracks/names", body)
    };
    for wrong in ["{artist}", "{title}/{n}", "{title} {bpm}", ""] {
        assert_eq!(rename(&ids, wrong, true).status, 422, "{wrong}");
    }
    let body = json!({ "tracks": ids, "pattern": "{title}" });
    assert_eq!(s.api(&Client::default(), "POST", "/tracks/names", body).status, 401);

    // What is shown before is what happens.
    let plan = rename(&ids, "{n}. {title}", true).ok();
    assert_eq!(
        (&plan[0]["to"], &plan[5]["to"]),
        (&json!("Songs/09. Song 0.wav"), &json!("Songs/14. Song 5.wav"))
    );
    assert!(songs.join("Artist 0 - Song 0.wav").exists(), "only shown");
    assert_eq!(rename(&ids, "{n}. {title}", false).ok(), plan);
    assert!(songs.join("09. Song 0.wav").exists() && !songs.join("Artist 0 - Song 0.wav").exists());
    let track = s.api(&admin, "GET", &format!("/tracks/{}", ids[0]), Value::Null).ok();
    assert_eq!(
        (&track["path"], &track["title"]),
        (&json!("Songs/09. Song 0.wav"), &json!("Song 0")),
        "the tags stay"
    );

    // Three with the same name, and characters that no name may have.
    let same = &ids[..3];
    let tags = json!({ "title": "Same", "artist": "AC/DC" });
    s.api(&admin, "POST", "/tracks/tags", json!({ "tracks": same, "tags": tags })).ok();
    let plan = rename(same, "{artist} - {title}", true).ok();
    let to: Vec<&str> = plan.as_array().unwrap().iter().map(|n| n["to"].as_str().unwrap()).collect();
    assert_eq!(
        to,
        ["Songs/AC_DC - Same.wav", "Songs/AC_DC - Same (2).wav", "Songs/AC_DC - Same (3).wav"]
    );
    assert_eq!(rename(same, "{artist} - {title}", false).ok(), plan);
    let again = rename(same, "{artist} - {title}", false).ok();
    assert!(again.as_array().unwrap().iter().all(|n| n["from"] == n["to"]), "{again}");
    assert_eq!(std::fs::read_dir(&songs).unwrap().count(), 6, "none was replaced");

    // One that cannot be renamed does not stop the others.
    s.api(&admin, "POST", "/tracks/trash", json!({ "tracks": [ids[5]] })).ok();
    let done = rename(&[ids[5].clone(), ids[4].clone()], "{title}", false).ok();
    assert_eq!(
        (&done[0]["problem"], &done[1]["problem"]),
        (&json!("the file is not available"), &Value::Null)
    );
    assert!(songs.join("Song 4.wav").exists());
    s.shut_down();
}
```

- [ ] **Paso 2: Ver que falla**

```bash
cargo test -p rustycast-server --test server many_files
```

Esperado: FAIL, estado `404` o `405` en lugar de `422`.

- [ ] **Paso 3: Implementar en `files.rs`.** Añadir a los `use`: `std::collections::HashSet`, `rustycast_downloads::naming::{Names, Pattern, PatternError}`, `serde::Serialize`, `utoipa::ToSchema`. Sustituir `free_name` por:

```rust
/// Adds a number to a name until it is free.
fn numbered_name(folder: &str, name: &str, free: impl Fn(&str) -> bool) -> String {
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    let join = |name: String| if folder.is_empty() { name } else { format!("{folder}/{name}") };
    (1u32..)
        .map(|n| match n {
            1 => join(name.to_owned()),
            n => join(format!("{stem} ({n}).{extension}")),
        })
        .find(|p| free(p))
        .expect("there is always another number")
}

/// Finds a name that is still free by adding a number.
pub fn free_name(media: &Path, folder: &str, name: &str) -> String {
    numbered_name(folder, name, |p| std::fs::symlink_metadata(media.join(p)).is_err())
}
```

Sustituir `rename_track` por lo siguiente. El cambio de mayúsculas usaba `rename` sin mirar, y en Linux podía reemplazar otro archivo:

```rust
/// Whether two paths are the same file, as on a disk that ignores upper and lower case.
fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::symlink_metadata(a), std::fs::symlink_metadata(b)) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

/// Gives a track another path. Never replaces another file. Call it with the files locked.
fn put(app: &App, track: &Track, to: &str) -> ApiResult<()> {
    let media = &app.config.media_dir;
    let (old, new) = (media.join(&track.path), media.join(to));
    if track.path.to_lowercase() == to.to_lowercase() && same_file(&old, &new) {
        std::fs::rename(&old, &new)?;
    } else {
        move_file(&old, &new)?;
    }
    if let Err(e) = app.store.move_track(track.id, to) {
        std::fs::rename(&new, &old)?;
        return Err(e.into());
    }
    Ok(())
}

pub fn rename_track(app: &App, id: i64, name: &str) -> ApiResult<()> {
    let _files = lock(&app.files);
    let track = app.store.track(id)?;
    let (folder, old) = track.path.rsplit_once('/').unwrap_or(("", &track.path));
    let name = clean_path(name)?;
    let extension = |n: &str| n.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    if name.contains('/') || extension(&name) != extension(old) {
        return Err(ApiError::invalid("the file name must keep its extension"));
    }
    let target = if folder.is_empty() { name } else { format!("{folder}/{name}") };
    put(app, &track, &target)
}

/// Checks a format of names that somebody wrote.
pub fn pattern(text: &str) -> ApiResult<Pattern> {
    Pattern::new(text.trim()).map_err(|e| match e {
        PatternError::TooLong => {
            ApiError::invalid("the format of names can have up to 200 characters")
        }
        PatternError::Slash => ApiError::invalid("the format of names cannot contain a slash"),
        PatternError::Unknown(piece) => {
            ApiError::invalid(format!("`{piece}` cannot be a part of names"))
        }
        PatternError::Same => {
            ApiError::invalid("the format of names needs the number or the title")
        }
    })
}

/// What a file is called afterwards.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct NewName {
    pub track: i64,
    /// Both relative to the media folder.
    pub from: String,
    pub to: String,
    /// Why it keeps its name.
    pub problem: Option<String>,
}

/// Names files after what is known about them, numbered from `first` in this order. With `dry_run`,
/// only tells what would happen.
pub fn rename_tracks(
    app: &App,
    ids: &[i64],
    pattern: &Pattern,
    first: usize,
    dry_run: bool,
) -> ApiResult<Vec<NewName>> {
    let media = &app.config.media_dir;
    let mut seen = HashSet::new();
    let ids: Vec<i64> = ids.iter().copied().filter(|id| seen.insert(*id)).collect();
    let last = first + ids.len().saturating_sub(1);
    let _files = lock(&app.files);
    // Paths that are free by now, and those that are not any more. The latter in lower case,
    // because some disks make no difference.
    let (mut left, mut taken) = (HashSet::new(), HashSet::new());
    let mut names = Vec::with_capacity(ids.len());
    for (i, id) in ids.into_iter().enumerate() {
        let track = app.store.track(id)?;
        let from = track.path.clone();
        if let Err(e) = writable(&track) {
            names.push(NewName { track: id, to: from.clone(), from, problem: Some(e.message) });
            continue;
        }
        let (folder, old) = from.rsplit_once('/').unwrap_or(("", &from));
        let extension = old.rsplit_once('.').map_or("", |p| p.1);
        let known = Names {
            artist: &track.artist,
            title: &track.title,
            album: &track.album,
            year: track.year,
        };
        let name = clean_name(&format!("{}.{extension}", pattern.name(&known, first + i, last)));
        let to = numbered_name(folder, &name, |p| {
            let (key, file) = (p.to_lowercase(), media.join(p));
            p == from
                || !taken.contains(&key)
                    && (left.contains(p)
                        || std::fs::symlink_metadata(&file).is_err()
                        || key == from.to_lowercase() && same_file(&media.join(&from), &file))
        });
        let moved = if dry_run || to == from { Ok(()) } else { put(app, &track, &to) };
        let problem = moved.err().map(|e| e.message);
        if problem.is_none() {
            taken.insert(to.to_lowercase());
            if to != from {
                left.insert(from.clone());
            }
        }
        names.push(NewName { track: id, from, to, problem });
    }
    Ok(names)
}
```

- [ ] **Paso 4: Añadir la ruta** en `http/api/library.rs`. Registrar `.routes(routes!(rename_many))` después de `rename`, y después de esa función:

```rust
fn one() -> u32 {
    1
}

#[derive(Deserialize, ToSchema)]
struct NewNames {
    /// In the order of their numbers.
    tracks: Vec<i64>,
    /// Made of `{n}`, `{artist}`, `{title}`, `{album}`, `{year}` and other text, with at least the
    /// number or the title. Without the extension, which stays.
    pattern: String,
    /// The number of the first one.
    #[serde(default = "one")]
    #[schema(default = 1, maximum = 99999)]
    first: u32,
    /// Only tell what would happen.
    #[serde(default)]
    dry_run: bool,
}

/// Rename many files after their tags. Those that cannot be renamed say why and stop no others.
#[utoipa::path(post, path = "/tracks/names", tag = "library",
    responses((status = OK, body = Vec<library::NewName>)))]
async fn rename_many(
    State(app): State<Arc<App>>,
    auth: Auth,
    Json(body): Json<NewNames>,
) -> ApiResult<Json<Vec<library::NewName>>> {
    let tracks = TrackIds { tracks: body.tracks }.check()?;
    let pattern = library::pattern(&body.pattern)?;
    if body.first > 99_999 {
        return Err(ApiError::invalid("the first number can be up to 99999"));
    }
    let first = body.first as usize;
    if body.dry_run {
        auth.need(Role::Manager)?;
        return app
            .blocking(move |a| {
                auth.owns(a, &tracks)?;
                library::rename_tracks(a, &tracks, &pattern, first, true).map(Json)
            })
            .await;
    }
    let detail = format!("{} tracks: {}", tracks.len(), body.pattern);
    change(app, auth, tracks.clone(), "track.rename", detail, move |a| {
        library::rename_tracks(a, &tracks, &pattern, first, false).map(Json)
    })
    .await
}
```

- [ ] **Paso 5: Traducir los mensajes** en `web/src/lib/messages.ts`, después de `'the file name must keep its extension'`:

```ts
  'the format of names can have up to 200 characters':
    'El formato de los nombres puede tener hasta 200 caracteres',
  'the format of names cannot contain a slash':
    'El formato de los nombres no puede contener una barra',
  '`{}` cannot be a part of names': '«{}» no puede ser parte de los nombres',
  'the format of names needs the number or the title':
    'El formato de los nombres necesita el número o el título',
  'the first number can be up to 99999': 'El primer número puede ser hasta 99999',
```

- [ ] **Paso 6: Ver que todo pasa y actualizar la API**

```bash
cargo test -p rustycast-server && cargo clippy --workspace --all-targets -- -D warnings
cd web && pnpm run api && pnpm exec prettier --write openapi.json src/lib/schema.d.ts && pnpm run test
```

Esperado: PASS. `git diff web/openapi.json` solo añade `/tracks/names`, `NewNames` y `NewName`.

- [ ] **Paso 7: Commit**

```bash
git add -A && git commit -m "feat(library): rename many files at once"
```

---

### Tarea 3: Renombrar varios archivos, en el panel

**Archivos:**
- Crear: `web/src/lib/names.ts`, `web/src/ui/NamePattern.svelte`, `web/src/pages/RenameTracks.svelte`
- Modificar: `web/src/pages/Library.svelte`, `web/src/lib/texts.ts`
- Probar: `web/e2e/smoke.spec.ts`

**Interfaces:**
- Consume: `POST /api/v1/tracks/names` de la tarea 2.
- Produce: `USUAL` en `lib/names.ts`; `<NamePattern bind:value numbered? />`, que la tarea 4 usa en las opciones de descarga.

- [ ] **Paso 1: Escribir la prueba** en `smoke.spec.ts`, en `files are managed like on a computer`, justo después de `await button('Undo').click()` y su `toHaveCount(6)`:

```ts
  // Several names at once, and back again
  await row(/Tone 220/).click()
  await row(/Tone 330/).click({ modifiers: ['Shift'] })
  await page.keyboard.press('F2')
  const names = page.getByRole('dialog', { name: 'Rename' })
  await names.getByLabel('File names').fill('{title}')
  await names.getByLabel('File names').press('Home')
  await names.getByRole('button', { name: 'Insert: Number' }).click()
  await expect(names.getByLabel('File names')).toHaveValue('{n}{title}')
  await expect(names.getByRole('cell', { name: '01Tone 220.wav' })).toBeVisible()
  await names.getByRole('button', { name: 'Rename (3)' }).click()
  await expect(page.getByText('3 files renamed')).toBeVisible()
  await expect(page.getByText('01Tone 220.wav')).toBeVisible()
  await button('Undo').click()
  await expect(page.getByText('01Tone 220.wav')).toHaveCount(0)
  await expect(row(/Tone/)).toHaveCount(6)
```

- [ ] **Paso 2: Ver que falla**

```bash
cd web && pnpm run build && cargo build -p rustycast-server && cargo build -p rustycast-downloads --features fake --example fake-releases && pnpm run e2e
```

Esperado: FAIL en `files are managed like on a computer`, no aparece el diálogo `Rename`.

- [ ] **Paso 3: Crear `web/src/lib/names.ts`**

```ts
/** How files are named if nobody wants something else. The same as in the server. */
export const USUAL = '{artist} - {title}'
```

- [ ] **Paso 4: Crear `web/src/ui/NamePattern.svelte`**

```svelte
<script lang="ts">
  import { t, type Key } from '../lib/i18n.svelte'

  let {
    value = $bindable(),
    numbered = true,
  }: {
    value: string
    /** Whether the songs have an order that can be part of their names. */
    numbered?: boolean
  } = $props()

  const PIECES: [string, Key][] = [
    ['{n}', 'names.number'],
    ['{artist}', 'track.artist'],
    ['{title}', 'track.title'],
    ['{album}', 'track.album'],
    ['{year}', 'track.year'],
  ]
  const pieces = $derived(PIECES.filter(([piece]) => numbered || piece !== '{n}'))
  const id = $props.id()
  let input: HTMLInputElement

  /** Where the cursor is, or instead of what is selected. */
  function insert(piece: string) {
    const end = input.value.length
    input.setRangeText(piece, input.selectionStart ?? end, input.selectionEnd ?? end, 'end')
    value = input.value
    input.focus()
  }
</script>

<div class="grid content-start gap-1">
  <label class="label" for="{id}-names">{t('names.label')}</label>
  <input
    id="{id}-names"
    class="input"
    type="text"
    bind:this={input}
    bind:value
    aria-describedby="{id}-help"
    autocomplete="off"
    autocapitalize="off"
    spellcheck="false"
    maxlength="200"
  />
  <div class="flex flex-wrap gap-1">
    {#each pieces as [piece, name] (piece)}
      <button
        type="button"
        class="btn"
        aria-label={t('names.insert', { piece: t(name) })}
        onclick={() => insert(piece)}
      >
        {t(name)}
      </button>
    {/each}
  </div>
  <span class="hint" id="{id}-help">{t('names.help')}</span>
</div>
```

- [ ] **Paso 5: Crear `web/src/pages/RenameTracks.svelte`**

```svelte
<script lang="ts">
  import { api, ApiError, ok, type S } from '../lib/api'
  import { errorText, serverText, t } from '../lib/i18n.svelte'
  import { USUAL } from '../lib/names'
  import { attempt } from '../lib/toast.svelte'
  import { leaf } from '../lib/tree'
  import Dialog from '../ui/Dialog.svelte'
  import Field from '../ui/Field.svelte'
  import NamePattern from '../ui/NamePattern.svelte'

  let {
    tracks,
    onclose,
    ondone,
  }: {
    /** In the order of their numbers. */
    tracks: number[]
    onclose: () => void
    ondone: (names: S['NewName'][]) => void
  } = $props()

  /** More rows help nobody. */
  const SHOWN = 200
  const id = $props.id()
  let pattern = $state(USUAL)
  let first = $state<number | null>(1)
  let names = $state.raw<S['NewName'][]>([])
  let problem = $state('')
  let sending = $state(false)
  const changed = $derived(names.filter((n) => !n.problem && n.from !== n.to).length)

  const send = (dry_run: boolean) =>
    ok(api.POST('/api/v1/tracks/names', { body: { tracks, pattern, first: first ?? 1, dry_run } }))

  let run = 0
  $effect(() => {
    void [pattern, first]
    const mine = ++run
    const timer = setTimeout(async () => {
      try {
        const answer = await send(true)
        if (mine === run) [names, problem] = [answer, '']
      } catch (e) {
        const text = e instanceof ApiError ? errorText(e) : t('error.unknown')
        if (mine === run) [names, problem] = [[], text]
      }
    }, 250)
    return () => clearTimeout(timer)
  })

  async function save(e: SubmitEvent) {
    e.preventDefault()
    if (sending || !changed) return
    sending = true
    let done: S['NewName'][] = []
    const worked = await attempt(async () => (done = await send(false)))
    sending = false
    if (!worked) return
    ondone(done)
    onclose()
  }
</script>

<Dialog title={t('rename')} {onclose} wide>
  <form id="{id}-form" class="grid gap-4" onsubmit={save}>
    <NamePattern bind:value={pattern} />
    {#if pattern.includes('{n}')}
      <Field label={t('names.first')} class="w-40">
        <input class="input" type="number" min="0" max="99999" step="1" bind:value={first} />
      </Field>
    {/if}
    {#if problem}
      <p class="text-sm text-bad" role="status">{problem}</p>
    {:else}
      <div class="overflow-x-auto">
        <table class="w-full text-left text-sm">
          <thead>
            <tr>
              <th class="label py-1 pr-4">{t('names.old')}</th>
              <th class="label py-1">{t('names.new')}</th>
            </tr>
          </thead>
          <tbody>
            {#each names.slice(0, SHOWN) as n (n.track)}
              <tr class="border-t border-line align-top">
                <td class="py-1 pr-4 break-words text-soft">{leaf(n.from)}</td>
                <td class="py-1 break-words">
                  {#if n.problem}
                    <span class="text-bad">{serverText(n.problem)}</span>
                  {:else}
                    {leaf(n.to)}
                  {/if}
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
        {#if names.length > SHOWN}
          <p class="hint">{t('names.more', { n: names.length - SHOWN })}</p>
        {/if}
      </div>
    {/if}
  </form>
  {#snippet footer()}
    <button class="btn btn-primary" form="{id}-form" aria-disabled={sending || !changed}>
      {t('names.apply', { n: changed })}
    </button>
  {/snippet}
</Dialog>
```

- [ ] **Paso 6: Usarlo en `Library.svelte`**

Importar `RenameTracks from './RenameTracks.svelte'` y ampliar el tipo de `dialog` con `'names'`. Después de `ids`:

```ts
  /** As they are shown, and not as they were chosen. */
  const ordered = $derived((tracks ?? []).filter((x) => chosen.has(`t:${x.id}`)).map((x) => x.id))
  const several = $derived(manager && view !== 'trash' && !folders.length && ids.length > 1)
```

Sustituir la tecla F2 en `press`:

```ts
      F2: () => {
        if (chosen.size === 1) rename([...chosen][0]!)
        else if (several) dialog = 'names'
      },
```

En `actions`, después de la línea de `one ? … rename(one)`:

```ts
      ...(several
        ? [{ label: t('rename'), icon: PencilLine, run: () => (dialog = 'names') }]
        : []),
```

Después de `named`:

```ts
  /** Many files have new names. */
  function renamed(names: S['NewName'][]) {
    const done = names.filter((n) => !n.problem && n.from !== n.to)
    const failed = names.filter((n) => n.problem).map((n) => leaf(n.from))
    toasts.show(t('names.done', { n: done.length }))
    if (failed.length)
      toasts.show(`${t('tags.failed')}: ${failed.slice(0, 5).join(', ')}`, true)
    if (done.length)
      undo = async () => {
        // Backwards: some names were only free because of the one before.
        for (const n of [...done].reverse()) {
          const [params, body] = [{ path: { track: n.track } }, { name: leaf(n.from) }]
          await ok(api.PUT('/api/v1/tracks/{track}/name', { params, body }))
        }
      }
    chosen.clear()
    reload()
  }
```

Junto a los demás diálogos:

```svelte
{:else if dialog === 'names'}
  <RenameTracks tracks={ordered} onclose={() => (dialog = null)} ondone={renamed} />
```

- [ ] **Paso 7: Textos** en `texts.ts`, después de los de `tags.`:

```ts
  'names.label': ['File names', 'Nombres de archivo'],
  'names.number': ['Number', 'Número'],
  'names.insert': ['Insert: {piece}', 'Insertar: {piece}'],
  'names.help': [
    'The buttons insert what is known about each song. What is empty is left out.',
    'Los botones insertan lo que se sabe de cada canción. Lo vacío se omite.',
  ],
  'names.first': ['First number', 'Primer número'],
  'names.old': ['Now', 'Ahora'],
  'names.new': ['Then', 'Después'],
  'names.more': ['And {n} more', 'Y {n} más'],
  'names.apply': ['Rename ({n})', 'Cambiar nombre ({n})'],
  'names.done': ['{n} files renamed', '{n} archivos renombrados'],
```

- [ ] **Paso 8: Ver que todo pasa**

```bash
cd web && pnpm exec prettier --write src e2e && pnpm run check && pnpm run test && pnpm run build && cargo build -p rustycast-server && pnpm run e2e
```

Esperado: PASS.

- [ ] **Paso 9: Commit**

```bash
git add web && git commit -m "feat(web): rename many files, with a look at the names before"
```

---

### Tarea 4: Formato en descargas y vigilancias

**Archivos:**
- Modificar: `crates/rustycast-store/src/downloads.rs` (`DownloadOptions`, `Download`)
- Modificar: `crates/rustycast-server/src/downloads/{import,song,preview,watch}.rs`
- Modificar: `web/src/pages/downloads/{Options,WatchDialog}.svelte`, `web/src/lib/messages.ts`, `web/openapi.json`, `web/src/lib/schema.d.ts`
- Probar: `crates/rustycast-store/tests/store.rs`, `crates/rustycast-server/tests/server/downloads.rs`

**Interfaces:**
- Consume: `naming::{USUAL, Names, Pattern}`, `library::pattern`, `<NamePattern>`.
- Produce: `DownloadOptions.name: String`; `Download.position: i64`, desde 0; `import(app, batch, song, folder, extension, cover, name: &str)`.

- [ ] **Paso 1: Escribir las pruebas**

En `store.rs`, módulo `downloads`:

```rust
    #[test]
    fn options_from_before_have_the_usual_names() {
        let old = r#"{"format":"mp3","quality":128,"folder":"","subfolder":false,"playlist":null}"#;
        let options: DownloadOptions = serde_json::from_str(old).unwrap();
        assert_eq!(options.name, "{artist} - {title}");
        assert_eq!(DownloadOptions::default().name, options.name);
    }
```

En `tests/server/downloads.rs`, añadir `"name": "{artist} - {title}"` al objeto `expected` de `a_playlist_arrives_in_the_library`, y al final del archivo:

```rust
#[test]
fn files_are_named_as_somebody_wants() {
    let (s, _fake, admin) = installed();
    let named = |name: &str| {
        json!({ "format": "mp3", "quality": 128, "folder": "Numbered", "name": name })
    };
    let list = "https://www.youtube.com/playlist?list=PLmixed";
    for wrong in ["{artist}", "{title}/x", "{title} {bpm}"] {
        assert_eq!(s.get(&admin, list, &[0], named(wrong)).status, 422, "{wrong}");
    }
    // The number is the place among the chosen ones. What is not known leaves no trace.
    s.get(&admin, list, &[0, 2], named("{n} {title} [{album}]")).ok();
    let history = s.downloaded(&admin);
    assert_eq!(all(&history, "state"), ["done", "done"], "{history}");
    let folder = s.dir.path().join("media/Numbered");
    for name in ["01 Song 1 [Album 1].mp3", "02 Song 4.mp3"] {
        assert!(folder.join(name).exists(), "{name}");
    }

    // Songs that are added later have no place.
    let list = "https://www.deezer.com/playlist/1";
    assert_eq!(s.watch(&admin, list, false, named("{n} {title}")).status, 422);
    let w = s.watch(&admin, list, false, named("{title}")).ok();
    assert_eq!(w["options"]["name"], "{title}");
    let change = json!({ "options": named("{title} ({n})") });
    assert_eq!(s.api(&admin, "PATCH", &format!("{W}/{}", w["id"]), change).status, 422);
    s.shut_down();
}
```

- [ ] **Paso 2: Ver que fallan**

```bash
cargo test -p rustycast-store options_from_before; cargo test -p rustycast-server --test server files_are_named
```

Esperado: la primera no compila (`no field name`); la segunda falla, porque `deny_unknown_fields` rechaza `name`.

- [ ] **Paso 3: Datos** en `rustycast-store/src/downloads.rs`. Importar `rustycast_downloads::naming::USUAL`. En `DownloadOptions`, después de `playlist`:

```rust
    /// How the files are named, without the extension: `{n}`, `{artist}`, `{title}`, `{album}`,
    /// `{year}` and other text. The number is the place among the songs chosen together.
    #[serde(default = "usual_name")]
    #[schema(default = "{artist} - {title}")]
    pub name: String,
```

```rust
fn usual_name() -> String {
    USUAL.to_owned()
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            format: Format::default(),
            quality: usual_quality(),
            folder: String::new(),
            subfolder: false,
            playlist: None,
            name: usual_name(),
        }
    }
}
```

En `Download`, después de `batch`, y `position: r.get("position")?,` en la función `download`:

```rust
    /// Its place in the batch, from 0.
    #[serde(skip)]
    pub position: i64,
```

- [ ] **Paso 4: Validar.** En `check_options` de `preview.rs`, después de comprobar la calidad:

```rust
    options.name = options.name.trim().to_owned();
    crate::library::pattern(&options.name)?;
```

En `watch.rs`, importar `rustycast_downloads::naming::Pattern` y añadir:

```rust
/// What is added later has no place among the others.
fn unnumbered(options: DownloadOptions) -> ApiResult<DownloadOptions> {
    if Pattern::or_usual(&options.name).is_numbered() {
        return Err(ApiError::invalid("songs of a watched playlist have no number"));
    }
    Ok(options)
}
```

Usarlo en las dos llamadas que reciben opciones de una persona:

```rust
    // create
    let (options, folder) = check_options(app, auth, unnumbered(new.options)?, Some(title))?;
    // change
        let (options, folder) =
            check_options(app, auth, unnumbered(options)?, Some(&watch.title))?;
```

En `messages.ts`, junto a `'only playlists can be watched'`:

```ts
  'songs of a watched playlist have no number':
    'Las canciones de una lista vigilada no tienen número',
```

- [ ] **Paso 5: Aplicar.** En `import.rs`, añadir el parámetro `name: &str` al final de `import`, con el comentario `/// \`name\`: of the file, without its extension.`, y sustituir el cálculo de `name` por:

```rust
    let name = library::clean_name(&format!("{name}.{extension}"));
```

En `song.rs`, importar `rustycast_downloads::naming::{Names, Pattern}` y sustituir la llamada a `import`:

```rust
    let known =
        Names { artist: &song.artist, title: &song.title, album: &song.album, year: song.year };
    let count = |n: i64| usize::try_from(n).unwrap_or(0);
    let name = Pattern::or_usual(&options.name).name(
        &known,
        count(download.position) + 1,
        count(batch.total),
    );
    let track = import(app, batch.id, &song, &folder.0, extension, cover, &name)?;
```

- [ ] **Paso 6: Panel.** En `Options.svelte`, importar `NamePattern from '../../ui/NamePattern.svelte'`, añadir a las propiedades:

```ts
    numbered = true,
  }: {
    // …
    /** The songs have an order that can be part of their names. */
    numbered?: boolean
```

y después de la rejilla, antes de `{#if list}`:

```svelte
<NamePattern bind:value={options.name} {numbered} />
```

En `WatchDialog.svelte`, importar `USUAL` de `'../../lib/names'`, usar `<Options bind:options list={!!found} numbered={false} />` y cambiar el estado inicial:

```ts
  // The last options can have a number, which makes no sense here.
  const named = (o: S['DownloadOptions']) => (o.name?.includes('{n}') ? USUAL : o.name)
  let options = $state(
    untrack(() => ({ ...start, name: named(start) }) as Required<S['DownloadOptions']>),
  )
```

- [ ] **Paso 7: Ver que todo pasa y actualizar la API**

```bash
cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings
cd web && pnpm run api && pnpm exec prettier --write openapi.json src && pnpm run check && pnpm run test && pnpm run build && cargo build -p rustycast-server && pnpm run e2e
```

Esperado: PASS. En particular siguen pasando los nombres `Band 1, Guest - Song 1.mp3` y `… (2).mp3` de las pruebas de antes.

- [ ] **Paso 8: Commit**

```bash
git add -A && git commit -m "feat(downloads): choose how the files are named"
```

---

### Tarea 5: Corregir nombres antes de descargar

**Archivos:**
- Crear: `crates/rustycast-store/src/v6.sql`
- Modificar: `crates/rustycast-store/src/{db,downloads,watches}.rs`
- Modificar: `crates/rustycast-server/src/downloads/{preview,song}.rs`
- Modificar: `web/src/pages/downloads/{Found,Row}.svelte`, `web/src/lib/{texts,messages}.ts`, `web/openapi.json`, `web/src/lib/schema.d.ts`
- Probar: `crates/rustycast-store/tests/store.rs`, `crates/rustycast-server/tests/server/downloads.rs`, `web/e2e/smoke.spec.ts`

**Interfaces:**
- Consume: lo anterior.
- Produce: `GivenNames { title: String, artist: String }`; `NewSong { song: Song, again: bool, names: Option<GivenNames> }`; `Store::add_downloads(&NewBatch, &[NewSong])`; `Download.names: Option<GivenNames>`, visible en la API; `NewDownload.names: Vec<Correction { song: usize, title: String, artist: String }>`.

`Download.song` conserva lo que dice el sitio. Lo escrito a mano se guarda aparte y se aplica al importar, así que la búsqueda de Spotify y Deezer y los reintentos no cambian.

- [ ] **Paso 1: Escribir las pruebas**

En `store.rs`, módulo `downloads`, cambiar la última parte de `add`:

```rust
        let new_song = |s: &Song| NewSong { song: s.clone(), again: false, names: None };
        let songs: Vec<_> = songs.iter().map(new_song).collect();
        s.add_downloads(&new, &songs).unwrap()
```

y añadir:

```rust
    #[test]
    fn downloads_of_version_5_survive() {
        let (dir, s) = store();
        add(&s, "", &[song(link::Source::Youtube, "a", "Band", "Song")]);
        drop(s);
        let path = dir.path().join("test.db");
        let old = rusqlite::Connection::open(&path).unwrap();
        old.execute_batch("ALTER TABLE download DROP COLUMN names; PRAGMA user_version = 5")
            .unwrap();
        drop(old);
        let s = Store::open(path).unwrap();
        let d = next(&s, &[]).unwrap();
        assert_eq!((&d.song.title[..], d.position, d.names), ("Song", 0, None));
    }
```

En `tests/server/downloads.rs`, cambiar la última línea de `add_from`:

```rust
    let new = rustycast_store::NewSong { song: song.clone(), again: false, names: None };
    s.app.store.add_downloads(&batch, &[new]).unwrap()
```

y añadir:

```rust
#[test]
fn names_written_by_hand_count_more() {
    let (s, _fake, admin) = installed();
    let get = |link: &str, names: Value| {
        let preview = s.preview(&admin, link).ok()["id"].clone();
        let options = json!({ "format": "mp3", "quality": 128, "folder": "Mine" });
        let body = json!({ "preview": preview, "songs": [0], "names": names, "options": options });
        s.api(&admin, "POST", D, body)
    };
    let list = "https://www.youtube.com/playlist?list=PLmixed";
    assert_eq!(get(list, json!([{ "song": 0, "title": "  " }])).status, 422);
    // Names for a song that is not chosen do no harm.
    let names = json!([
        { "song": 0, "title": " Better\n", "artist": "Someone" },
        { "song": 1, "title": "Not chosen" }
    ]);
    get(list, names).ok();
    let done = s.downloaded(&admin)["downloads"][0].clone();
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!((&done["song"]["title"], &done["names"]["title"]), (&json!("Song 1"), &json!("Better")));
    let folder = s.dir.path().join("media/Mine");
    let tags = Tags::read(&folder.join("Someone - Better.mp3")).unwrap();
    assert_eq!(
        (tags.title.as_deref(), tags.artist.as_deref(), tags.album.as_deref()),
        (Some("Better"), Some("Someone"), Some("Album 1"))
    );
    assert_eq!(s.preview(&admin, list).ok()["songs"][0]["track"], done["track"], "still known");

    // The song is looked for with the names of the catalogue.
    let names = json!([{ "song": 0, "title": "Otra", "artist": "" }]);
    get("https://www.deezer.com/track/2", names).ok();
    let done = s.downloaded(&admin)["downloads"][0].clone();
    assert_eq!((&done["state"], &done["choice"]["id"]), (&json!("done"), &json!("song0000002")));
    assert!(folder.join("Otra.mp3").exists());
    s.shut_down();
}
```

- [ ] **Paso 2: Ver que fallan**

```bash
cargo test -p rustycast-store downloads
```

Esperado: no compila, `cannot find struct NewSong`.

- [ ] **Paso 3: Datos.** Crear `v6.sql` y añadir `include_str!("v6.sql"),` a `MIGRATIONS` en `db.rs`:

```sql
-- Title and artist that somebody wrote by hand, in JSON. They count more than those of the site.
ALTER TABLE download ADD COLUMN names TEXT;
```

En `downloads.rs`:

```rust
/// Names that somebody wrote by hand. They count more than those of the site.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct GivenNames {
    pub title: String,
    pub artist: String,
}

/// A song for the queue.
#[derive(Clone, Debug)]
pub struct NewSong {
    pub song: Song,
    /// Wanted although it is in the library.
    pub again: bool,
    pub names: Option<GivenNames>,
}
```

En `Download`, después de `song`, y `names: r.get::<_, Option<Json<_>>>("names")?.map(|j| j.0),` en la función `download`:

```rust
    /// What it is called in the library, if somebody knows better than the site.
    pub names: Option<GivenNames>,
```

Cambiar `insert_batch`, que recibe `songs: impl Iterator<Item = (&'a Song, bool, Option<&'a GivenNames>)>`, y su inserción:

```rust
    let mut insert = t.prepare(
        "INSERT INTO download (batch, position, source, source_id, song, again, names)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?;
    for (position, (song, again, names)) in songs.enumerate() {
        insert.execute(params![
            id,
            position as i64,
            name(&song.source),
            song.id,
            Json(song),
            again,
            names.map(Json)
        ])?;
    }
    Ok(id)
```

```rust
    pub fn add_downloads(&self, new: &NewBatch, songs: &[NewSong]) -> Result<i64> {
        self.write(|t| {
            insert_batch(t, new, songs.iter().map(|s| (&s.song, s.again, s.names.as_ref())))
        })
    }
```

En `watches.rs`, `queue`: `songs.iter().map(|song| (*song, false, None))`.

- [ ] **Paso 4: API** en `preview.rs`. Añadir `HashMap` y `rustycast_store::{GivenNames, NewSong}` a los `use`. En `NewDownload`, después de `songs`:

```rust
    /// Better names than those of the preview. The files and their tags get them.
    #[serde(default)]
    pub names: Vec<Correction>,
```

```rust
#[derive(Debug, Deserialize, ToSchema)]
pub struct Correction {
    /// Which song of the preview, counted from 0.
    pub song: usize,
    pub title: String,
    #[serde(default)]
    pub artist: String,
}

fn given(names: Vec<Correction>) -> ApiResult<HashMap<usize, GivenNames>> {
    let clean = |text: &str| {
        let text: String =
            text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(500).collect();
        text.trim().to_owned()
    };
    let checked = names.into_iter().map(|c| {
        let names = GivenNames { title: clean(&c.title), artist: clean(&c.artist) };
        if names.title.is_empty() {
            return Err(ApiError::invalid("a song needs a title"));
        }
        Ok((c.song, names))
    });
    checked.collect()
}
```

En `create`:

```rust
    let mut names = given(new.names)?;
    let mut seen = HashSet::new();
    let songs: Option<Vec<NewSong>> = new
        .songs
        .iter()
        .filter(|i| seen.insert(**i))
        .map(|i| {
            let s = preview.songs.get(*i)?;
            // Whoever chooses one that is there wants it again.
            let again = s.track.is_some();
            Some(NewSong { song: s.song.clone(), again, names: names.remove(i) })
        })
        .collect();
```

y el título de una canción suelta:

```rust
    let title = if title.is_empty() {
        let first = &songs[0];
        first.names.as_ref().map_or(&first.song.title, |n| &n.title).clone()
    } else {
        title
    };
```

En `messages.ts`: `'a song needs a title': 'Una canción necesita un título',`.

- [ ] **Paso 5: Aplicar** en `song.rs`, entre `set_download_song` y el cálculo de `known`:

```rust
    let song = match download.names {
        Some(names) => Song { title: names.title, artist: names.artist, ..song },
        None => song,
    };
```

- [ ] **Paso 6: Ver que pasan**

```bash
cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings
```

- [ ] **Paso 7: Prueba del panel.** En `download()` de `smoke.spec.ts`, antes de `await button('Download (3)').click()`:

```ts
  await found.getByRole('button', { name: /^Correct the names: Band 4/ }).click()
  // Not by its label alone, because a button that inserts the title has it too.
  await found.getByRole('textbox', { name: 'Title' }).fill('Song four')
```

y después de `await expect(rows.getByText('Done')).toHaveCount(2)`:

```ts
  await expect(rows.getByText('Song four')).toBeVisible()
```

- [ ] **Paso 8: Panel.** En `Found.svelte`, importar `PencilLine` y `Field from '../../ui/Field.svelte'`:

```ts
  /** Better names, by place. */
  const names = $state<Record<number, { title: string; artist: string }>>({})
  let editing = $state<number | null>(null)
  function correct(i: number) {
    const { title, artist } = found.songs[i]!
    names[i] ??= { title, artist }
    editing = editing === i ? null : i
  }
  /** Those that somebody really changed. */
  const given = (songs: number[]) =>
    songs.flatMap((i) => {
      const [now, before] = [names[i], found.songs[i]!]
      const same = !now || (now.title === before.title && now.artist === before.artist)
      return same ? [] : [{ song: i, title: now.title, artist: now.artist }]
    })
```

El envío pasa a `const body = { preview: found.id, songs, names: given(songs), options }`. Sustituir el `<li>` de cada canción:

```svelte
      {@const shown = names[i] ?? s}
      <li class="flex flex-wrap items-center gap-1 not-first:border-t not-first:border-line">
        <label class="flex min-h-11 min-w-0 grow basis-0 items-center gap-3 py-1.5 pl-4">
          <input type="checkbox" checked={chosen.has(i)} onchange={() => toggle(i)} />
          <span class="min-w-0 grow">
            <span class="block truncate text-sm font-medium">{shown.title || s.url}</span>
            <span class="hint block truncate">
              {shown.artist || '–'}{s.album ? ` · ${s.album}` : ''}
            </span>
          </span>
          {#if s.track != null}<span class="tag">{t('downloads.in_library')}</span>{/if}
          <span class="num hint">{clock(s.duration)}</span>
        </label>
        <button
          class="icon-btn"
          aria-expanded={editing === i}
          aria-label="{t('downloads.correct')}: {song(s)}"
          title={t('downloads.correct')}
          onclick={() => correct(i)}
        >
          <PencilLine size={16} />
        </button>
        <a
          class="icon-btn mr-2"
          href={s.url}
          target="_blank"
          rel="noreferrer"
          aria-label="{t('downloads.open')}: {song(s)}"
          title={t('downloads.open')}
        >
          <ExternalLink size={16} />
        </a>
        {#if editing === i && names[i]}
          <div class="grid basis-full gap-3 px-4 pb-3 sm:grid-cols-2">
            <Field label={t('track.title')}>
              <input class="input" bind:value={names[i].title} maxlength="500" />
            </Field>
            <Field label={t('track.artist')}>
              <input class="input" bind:value={names[i].artist} maxlength="500" />
            </Field>
          </div>
        {/if}
      </li>
```

En `Row.svelte`, `const name = $derived(d.names ?? d.song)`; usar `name.title || d.song.url`, `name.artist || '–'`, `seed={name.artist || name.title}` y `song(name)` en los `aria-label`. En `texts.ts`:

```ts
  'downloads.correct': ['Correct the names', 'Corregir los nombres'],
```

- [ ] **Paso 9: Ver que todo pasa y actualizar la API**

```bash
cd web && pnpm run api && pnpm exec prettier --write openapi.json src e2e && pnpm run check && pnpm run test && pnpm run build && cargo build -p rustycast-server && pnpm run e2e
```

- [ ] **Paso 10: Commit**

```bash
git add -A && git commit -m "feat(downloads): correct title and artist before a download"
```

---

### Tarea 6: Documentación y comprobación final

**Archivos:** `docs/library.md`, `docs/downloads.md`, este plan.

- [ ] **Paso 1: `docs/library.md`.** Cambiar "F2 to rename" por "F2 to rename one file or all selected ones" y añadir después de la lista:

```markdown
### Renaming many files

Select several tracks and choose **Rename**. The names are made from a format such as `{n} - {artist} - {title}`, and the buttons insert its parts. The table shows each name before anything changes.

- `{n}` numbers the files in the order in which you see them, with zeros in front: `01`, or `001` from 100 files on.
- What a track does not have is left out: without an artist, `{n} - {artist} - {title}` gives `01 - Title`.
- If a name is taken, the file gets a number, such as `Title (2)`. No file is replaced.
- Only the names of the files change, not title or artist. **Undo** brings the old names back.
```

- [ ] **Paso 2: `docs/downloads.md`.** Después del paso 3 de **Downloading music**:

```markdown
The pencil next to a song corrects its title and artist before the download. For songs of Spotify and Deezer, the search on YouTube still uses the names of the catalogue.

**File names** decides how the files are named, with the same parts as when you [rename many files](library.md#renaming-many-files). `{n}` is the place among the songs that you chose. Watched playlists have no `{n}`, because songs are added to them later.
```

- [ ] **Paso 3: Todas las comprobaciones de la CI**

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets --locked -- -D warnings && cargo test --workspace --locked
cd web && pnpm run lint && pnpm run check && pnpm run test && pnpm run e2e
```

- [ ] **Paso 4: Probar en la app**, con las herramientas falsas de `docs/development.md`, en el navegador integrado y a 375 px de ancho: renombrar varios, deshacer, descargar con número y con un nombre corregido, crear una vigilancia después de haber usado `{n}`. En español y con teclado.

- [ ] **Paso 5: Migración.** `git fetch && git ls-tree origin/main crates/rustycast-store/src/`. Si ya hay `v6.sql`, renombrar la de aquí al siguiente número, también en `db.rs` y en `downloads_of_version_5_survive`.

- [ ] **Paso 6: Commit**

```bash
git add -A && git commit -m "docs: names of files"
```

La revisión y el PR se deciden después con el usuario (superpowers:finishing-a-development-branch).
