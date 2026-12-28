# Listas dinámicas: plan de implementación

> **Para quien lo ejecute:** SUB-SKILL OBLIGATORIA: superpowers:executing-plans. Los pasos usan casillas (`- [ ]`).

**Objetivo:** una lista toma sola las canciones que cumplen reglas de tempo, tonalidad, género, artista, año, carpeta y fecha de alta.

**Arquitectura:** `rules.rs` decide en Rust si una canción cumple. SQLite llama a esa función desde las dos consultas que definen una lista, `members()` y `belongs()`. Nada se copia ni se guarda como resultado.

**Tecnología:** Rust, rusqlite con la opción `functions`, axum, utoipa, Svelte 5, Vitest, Playwright.

**Especificación:** [2026-12-27-dynamic-playlists-design.md](../specs/2026-12-27-dynamic-playlists-design.md)

## Restricciones globales

- Todas las reglas a la vez; dentro de una regla basta un valor. Sin reglas no entra ninguna canción por esta vía.
- 20 reglas por lista, 50 valores por regla, 200 caracteres por valor.
- Una canción sin el dato no cumple la regla, salvo en "no es".
- Sin crates nuevos: solo opciones y crates que el proyecto ya usa.
- Textos del panel en inglés y español. Mensajes del servidor traducidos en `messages.ts`.
- Primero la prueba, después el código. Commits con `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`.

## Archivos

| Archivo | Cambio |
|---|---|
| `crates/rustycast-store/src/rules.rs` | Nuevo. Tipo `TrackRule`, comparación y función de SQLite |
| `crates/rustycast-store/src/v9.sql` | Nuevo. Columna `playlist.rules` |
| `crates/rustycast-store/src/{db,folders,library,stations,model}.rs` | Conectar lo anterior |
| `crates/rustycast-server/src/http/api/rules.rs` | Nuevo. Guardar, vista previa y sugerencias |
| `crates/rustycast-server/src/system.rs` | Leer otra vez cada hora |
| `crates/rustycast-server/tests/server/rules.rs` | Nuevo. Pruebas de la API |
| `web/src/lib/rules.ts`, `web/src/pages/PlaylistRules.svelte` | Nuevos. Sección Reglas |
| `web/src/pages/{Playlist,Playlists}.svelte` | Uso y etiqueta |
| `docs/library.md` | Explicación |

## Tarea 1: decidir si una canción cumple

**Produce:**

```rust
pub enum TrackRule { // {"type": "tempo", ...}
    Tempo { min: Option<f64>, max: Option<f64> },
    Key { keys: Vec<MusicalKey>, compatible: bool },
    Genre { values: Vec<String>, not: bool },
    Artist { values: Vec<String>, not: bool },
    Year { min: Option<i64>, max: Option<i64> },
    Folder { values: Vec<String>, not: bool },
    Added { days: Option<u32>, from: Option<Date>, to: Option<Date> },
}
pub(crate) struct Song<'a> { bpm: Option<f64>, key: Option<i64>, genre: &'a str, artist: &'a str,
    year: Option<i64>, folder: &'a str, added_at: i64 }
pub(crate) struct Matcher; // Matcher::new(&[TrackRule]); fn accepts(&self, &Song, now: i64) -> bool
pub(crate) fn register(c: &Connection) -> rusqlite::Result<()>; // song_matches(rules, bpm, key, genre, artist, year, folder, added_at)
```

- [ ] Pruebas unitarias en `rules.rs`: límites de tempo y año, dato que falta, tonalidad compatible, varios géneros, acentos, "Deep House" no es "House", "no es" sin dato, artista con invitados, subcarpeta, `Fiestas` no está en `Fiesta`, últimos N días, desde y hasta, todas las reglas a la vez, sin reglas.
- [ ] `cargo test -p rustycast-store rules` falla.
- [ ] Implementar. Los textos se simplifican una vez al crear `Matcher`.
- [ ] La prueba pasa. Commit.

## Tarea 2: listas con reglas en la base de datos

**Consume:** `register`, `TrackRule`. **Produce:**

```rust
Playlist { rules: Vec<TrackRule>, .. }
Store::set_playlist_rules(&self, id: i64, rules: &[TrackRule]) -> Result<()>
Store::preview_rules(&self, playlist: i64, rules: &[TrackRule]) -> Result<RulePreview>
    // RulePreview { total: i64, seconds: f64, first: Vec<Track>, waiting: i64 }
Store::track_values(&self, field: ValueField, search: &str, visible_to: Option<&[i64]>) -> Result<Vec<TrackValue>>
    // ValueField::{Genre, Artist}; TrackValue { value: String, tracks: i64 }
Store::has_moving_rules(&self, station: i64) -> Result<bool>
```

- [ ] Pruebas en `tests/store.rs`: `candidates`, `tracks(playlist)`, "sin lista" y pedidos coinciden; canción a mano y por regla sale una vez con su peso; carpeta limitada; compartir, independizar y borrar la original; renombrar carpeta; JSON ilegible no rompe la lista; migrar desde la versión 8; 20 000 canciones y 7 reglas en menos de 200 ms (sin optimizar se permite más).
- [ ] Fallan. Implementar: `v9.sql`, `register` en el escritor y en cada lector, condición `o.rules != '[]' AND song_matches(...)` en `members()` y `belongs()`, copia en `release`, carpetas en `move_folder`.
- [ ] Pasan junto con todas las anteriores. Commit.

## Tarea 3: API y actualización

**Produce:** `PUT …/rules` con `{ "rules": [...] }`, `POST …/rules/preview`, `GET /tracks/values?field=&search=`.

- [ ] Pruebas en `tests/server/rules.rs`: guardar y leer; vista previa igual a lo guardado; `422` por rango al revés, regla sin valores, demasiadas reglas y carpeta ajena; `409` en una lista prestada; `403` para operador; sugerencias solo de carpetas visibles; corregir el BPM cambia la lista.
- [ ] Fallan. Implementar `http/api/rules.rs`, y en `housekeeping` llamar `invalidate()` cada hora para las estaciones con `has_moving_rules`.
- [ ] Pasan. Regenerar `openapi.json` y `schema.d.ts`. Traducir mensajes. Commit.

## Tarea 4: panel

- [ ] Prueba de `lib/rules.ts`: `blank(type)` crea una regla vacía y `complete(rule)` dice si se puede preguntar por ella.
- [ ] `PlaylistRules.svelte`: filas por tipo, menú **Agregar regla**, vista previa con pausa de 300 ms, **Guardar** y **Descartar**, y solo lectura en listas prestadas.
- [ ] Etiqueta **Dinámica** en `Playlists.svelte`.
- [ ] Prueba de navegador: crear, ver contador, guardar, recargar, quitar; ancho de 390 px. Mirar capturas. Commit.

## Tarea 5: entrega

- [ ] Documentar en `docs/library.md`.
- [ ] `cargo fmt`, `clippy -D warnings`, todas las pruebas de Rust, `pnpm run lint`, `check`, `test` y `e2e`.
- [ ] PR hacia `main`. La versión 0.8.0 solo con permiso del usuario.
