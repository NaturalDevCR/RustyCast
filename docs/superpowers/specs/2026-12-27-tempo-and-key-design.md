# Tempo y tonalidad: especificación de diseño

- **Fecha:** 2026-12-27
- **Estado:** diseño y especificación aprobados el 2026-12-27
- **Versión:** la siguiente a 0.5, en una rama nueva desde `main`
- **Alcance:** fase 1 de 4. Las otras fases tendrán su propia especificación

## 1. Objetivo

Cada canción de la biblioteca tiene su tempo (BPM) y su tonalidad en código Camelot, el que usan los DJ. Se ven, se filtran y se corrigen desde el panel. Son la base de las playlists dinámicas y de un AutoDJ que mezcla por tempo y tonalidad.

### Criterios de éxito

1. Una canción nueva muestra BPM y tonalidad al terminar su análisis, sin que nadie haga nada.
2. Una biblioteca existente se completa sola en segundo plano, sin cortes en la transmisión y sin perder ajustes manuales.
3. Se pueden listar las canciones de 120 a 126 BPM compatibles con `8A`.
4. Un valor equivocado se corrige en el panel, y ningún análisis posterior pisa la corrección.
5. El detector alcanza los mínimos de la sección 9 con música real del usuario.

### Fases

| Fase | Contenido |
|---|---|
| **1. Detección** | Esta especificación |
| 2. Playlists dinámicas | Reglas por BPM, tonalidad, género, año, artista, carpeta y fecha de alta |
| 3. AutoDJ armónico | Preferir tempo cercano y tonalidad compatible al elegir |
| 4. Igualar beats | Ajustar la velocidad sin cambiar el tono y alinear los golpes |

Con las cuatro fases, el AutoDJ decidirá en este orden, según lo pedido por el usuario:

1. **Igualar beats**, si hay una candidata de tempo cercano, tonalidad compatible y beats fiables.
2. **La mejor disponible** en tempo y tonalidad, con el crossfade normal.
3. **El modo normal** de hoy, si faltan datos o nada es compatible.

La anti-repetición y los horarios mandan siempre sobre estas preferencias.

### Fuera de alcance

Playlists dinámicas, cambios en el AutoDJ o en el mezclador, escribir BPM o tonalidad en los archivos, editar la posición de los beats, detectar compases y cambiar el tempo en lote.

## 2. Decisiones principales

| Decisión | Motivo |
|---|---|
| `stratum-dsp` como detector, detrás de un módulo propio | Es Rust sin C, con licencia MIT o Apache-2.0, y da BPM, tonalidad y beats. El módulo propio permite cambiarlo sin tocar lo demás |
| Versión fijada con `=2.2.0` | El proyecto es joven y publicó varias versiones mayores y menores en pocos días. Una actualización puede cambiar los resultados |
| Guardar por separado el valor manual, el de la etiqueta y el detectado | Corregir o reanalizar nunca destruye otro dato, y siempre se puede volver al automático |
| La etiqueta manda sobre la detección | Suele venir de un programa de DJ o de alguien que la revisó |
| La corrección va solo a la base de datos | Igual que los puntos de mezcla. No se modifican los archivos del usuario |
| Guardar los beats desde ahora | La fase 4 los necesita, y así no hay que reanalizar la biblioteca |
| No guardar el primer golpe del compás | El detector declara entre 35 y 42 % de acierto, insuficiente para usarlo |

### Precisión declarada

Cifras de la documentación de `stratum-dsp` 2.2.0. RustyCast todavía no las ha comprobado.

| Medida | Acierto | Conjunto |
|---|---|---|
| BPM, ±4 % | 71,9 % | GiantSteps Tempo |
| BPM, contando también doble, triple, mitad y tercio | 85,9 % | GiantSteps Tempo |
| Tonalidad exacta | 56,3 % | GiantSteps Key |
| Posición de los beats (F) | 77,0 a 78,8 % | GTZAN, Ballroom |

Los conjuntos GiantSteps son de música electrónica. Por eso el diseño supone que habrá errores: muestra los valores dudosos, respeta las etiquetas y permite corregir.

## 3. Arquitectura

```text
archivo ─ decodificar ─┬─ sonoridad, cues, forma de onda, huella   (ya existe)
                       └─ mono 44,1 kHz ─ detector ─ BPM, tonalidad, beats
etiquetas ─ BPM, tonalidad ──────────────────────────┐
corrección manual ───────────────────────────────────┴─ base de datos ─ API ─ panel
```

| Lugar | Cambio |
|---|---|
| `rustycast-media/src/key.rs` | Nuevo. Tipo `MusicalKey`: Camelot, lectura de otras notaciones y compatibilidad. Funciones puras |
| `rustycast-media/src/rhythm.rs` | Nuevo. Único lugar que conoce `stratum-dsp` |
| `rustycast-media/src/analyze.rs` | Entrega el audio a `rhythm` en la misma pasada |
| `rustycast-media/src/tags.rs` | Lee BPM y tonalidad |
| `rustycast-media/src/resample.rs` | Acepta cualquier frecuencia de destino, no solo 48 kHz |
| `rustycast-store/src/v6.sql`, `library.rs` | Columnas, consultas y filtros |
| `rustycast-server/src/library/analyze.rs` | Completa la biblioteca existente |
| `rustycast-server/src/http/api/library.rs` | Filtros y corrección manual |
| `web` | Columnas, filtros y edición |

`rustycast-engine`, `rustycast-scheduler` y `rustycast-dsp` no cambian.

## 4. Detección

`rhythm` recibe el audio ya decodificado, por bloques, y devuelve:

```rust
pub struct Rhythm {
    /// Rounded to two decimals.
    pub bpm: Option<f64>,
    pub bpm_confidence: f32,
    pub key: Option<MusicalKey>,
    pub key_confidence: f32,
    /// Seconds from the start of the file.
    pub beats: Vec<f32>,
    /// 0 when the beats are unusable.
    pub stability: f32,
}

/// Increases when results change enough to analyze the library again.
pub const RHYTHM_VERSION: i64 = 1;
```

- **Entrada.** El detector está ajustado para mono a 44,1 kHz y necesita la canción entera en memoria. La conversión ocurre bloque a bloque, para no guardar dos copias. Son unos 11 MB por minuto.
- **Duración.** Se analizan audios de 30 segundos a 10 minutos. Los jingles no tienen un tempo útil, y las sesiones largas tienen varios y ocuparían demasiada memoria. Al pasar de 10 minutos se libera el búfer y se sigue con el resto del análisis.
- **Sin resultado.** Un BPM de 0 o fuera de 20 a 300 se guarda como vacío. Una canción casi silenciosa no se envía al detector.
- **Beats.** Son segundos desde el inicio del archivo. El detector recorta silencios, así que una prueba con silencio inicial debe confirmar que las posiciones no se desplazan.
- **Fallos.** Un error o un `panic` del detector deja la canción sin BPM ni tonalidad y escribe un aviso en el registro. Nunca marca la canción como fallida ni la saca de la programación.

### Valores dudosos

Un valor detectado es dudoso cuando su confianza está por debajo de un umbral. Hay un umbral para el BPM y otro para la tonalidad, como constantes en `rhythm.rs`, que se fijan con la medición de la sección 9. Los valores manuales y los de etiquetas nunca son dudosos.

## 5. Tonalidad

`MusicalKey` guarda un número de 0 a 23: `(número Camelot − 1) × 2`, más 1 si la letra es B. Así el orden de la base de datos es 1A, 1B, 2A… 12B.

| Número | A (menor) | B (mayor) |
|---|---|---|
| 1 | La♭ m | Si |
| 2 | Mi♭ m | Fa♯ |
| 3 | Si♭ m | Re♭ |
| 4 | Fa m | La♭ |
| 5 | Do m | Mi♭ |
| 6 | Sol m | Si♭ |
| 7 | Re m | Fa |
| 8 | La m | Do |
| 9 | Mi m | Sol |
| 10 | Si m | Re |
| 11 | Fa♯ m | La |
| 12 | Re♭ m | Mi |

**Compatibles** con una tonalidad: ella misma, el número anterior y el siguiente con la misma letra, y el mismo número con la otra letra. Después del 12 viene el 1. Por ejemplo, con `8A` van `8A`, `7A`, `9A` y `8B`.

**Lectura de etiquetas.** Sin distinguir mayúsculas en los nombres largos:

- Camelot: `8A`, `08A`.
- Open Key: `1m`, `1d`.
- Nombres: `Am`, `A minor`, `Amin`, `C`, `C major`, `Cmaj`, con `#`, `♯`, `b` o `♭`, y sus equivalentes, como `G#m` y `Abm`.

Lo que no se reconoce se ignora, igual que un BPM de etiqueta de 0 o fuera de 20 a 300. El BPM se toma del campo decimal y, si no existe, del entero. En MP3 solo existe el entero.

## 6. Datos

`v6.sql` añade a `track`:

| Columna | Contenido |
|---|---|
| `bpm`, `music_key` | Corrección manual |
| `tag_bpm`, `tag_key` | Lo que dice el archivo |
| `auto_bpm`, `auto_key` | Lo detectado |
| `bpm_confidence`, `key_confidence` | De 0 a 1 |
| `rhythm` | Versión del detector que la procesó. 0 si ninguna |

La tabla nueva `track_rhythm` guarda por canción los beats, como `f32` en little-endian, y su estabilidad. Está aparte para que las listas de la biblioteca no la lean.

**Valor efectivo:** el manual; si no, el de la etiqueta; si no, el detectado. BPM y tonalidad se resuelven por separado. Filtros y orden usan el valor efectivo.

| Suceso | Efecto |
|---|---|
| El archivo cambia en el disco | Etiquetas releídas y detección repetida. Lo manual queda |
| Se editan etiquetas o carátula en el panel | Etiquetas releídas. Lo detectado y lo manual quedan |
| El archivo se mueve | Todo queda |
| **Analizar de nuevo** en el panel o la API | Detección repetida. Lo manual queda |

## 7. Biblioteca existente

- Los hilos de análisis atienden primero las canciones pendientes, como hoy. Solo cuando no queda ninguna toman canciones con `analysis = 'done'` y `rhythm` menor que `RHYTHM_VERSION`, empezando por las más nuevas.
- Ese paso lee las etiquetas y detecta. No repite sonoridad, cues, huella ni duplicados, y la canción sigue apareciendo como analizada.
- Al terminar se guarda `rhythm = RHYTHM_VERSION`, también si no hubo resultado, para no repetirla sin fin.
- Si el servidor se detiene a mitad, la canción vuelve a la cola en el siguiente arranque.
- Si falta el archivo, se trata igual que en el análisis normal.
- `LibraryStats` informa cuántas faltan en `rhythm_pending`, y el panel lo muestra junto a las canciones en análisis.
- Los hilos conservan su baja prioridad y su límite, `RUSTYCAST_ANALYSIS_THREADS`.

## 8. API y panel

### API

Cada `Track` incluye dos objetos con la misma forma:

```json
"tempo": { "value": 124.0, "source": "tag", "manual": null, "tag": 124.0, "auto": 123.97, "doubtful": false },
"key":   { "value": "8A", "source": "analysis", "manual": null, "tag": null, "auto": "8A", "doubtful": true }
```

`source` es `manual`, `tag`, `analysis` o `null`. `doubtful` se refiere al valor efectivo.

`GET /tracks` acepta además:

| Parámetro | Efecto |
|---|---|
| `bpm_min`, `bpm_max` | Rango, ambos incluidos y opcionales |
| `key` | Código Camelot |
| `compatible` | Con `key`, incluye las compatibles |
| `sort=tempo`, `sort=key` | Orden. Las canciones sin valor van siempre al final |

Una canción sin valor no aparece cuando se filtra por ese valor. Un código desconocido o un rango imposible responde `422`.

`PUT /tracks/{track}/rhythm` recibe `bpm` y `key`. `null` vuelve al automático. El BPM va de 20 a 300 y se redondea a dos decimales. Exige los mismos permisos que los puntos de mezcla y queda en la auditoría como `track.rhythm`.

### Panel

- **Lista:** columnas **BPM** y **Tonalidad**, ordenables. Se ocultan en pantallas estrechas, como las demás. El BPM se muestra sin decimales. Al pasar el cursor se ve el nombre de la tonalidad, por ejemplo «La menor».
- **Dudosos:** en tono atenuado y con `?`, además de un texto para lectores de pantalla.
- **Filtros:** BPM mínimo, BPM máximo, tonalidad y **Incluir compatibles**. Con un filtro activo la lista abarca las subcarpetas, como al buscar. Un botón los quita todos.
- **Detalle de la canción:** BPM con hasta dos decimales, botones **÷2** y **×2**, selector con las 24 tonalidades en código y nombre, origen de cada valor y **Volver al automático**.
- Textos en español e inglés, y uso completo con teclado.

## 9. Medición antes de integrar

Se hace en cuanto existe el módulo `rhythm`, antes de tocar el análisis, la base de datos o el panel. Un ejemplo de `rustycast-media`, `examples/rhythm.rs`, recibe una carpeta y un CSV con `archivo,bpm,tonalidad`, e imprime aciertos, tiempo y memoria máxima.

**Referencia:** unas 50 canciones del usuario, con géneros parecidos a los de su emisión. Si ya están analizadas con Mixed In Key, Traktor o Rekordbox, se usan esos valores. Si no, el usuario confirma los valores de la lista. Ni la música ni la lista entran en el repositorio.

| Medida | Mínimo |
|---|---|
| BPM a ±4 %, contando doble y mitad | 85 % |
| Tonalidad exacta o compatible | 70 % |

- También se informan el BPM estricto y la tonalidad exacta.
- Con las confianzas de esta medición se fijan los umbrales de los valores dudosos.
- Si no se alcanza un mínimo, el trabajo se detiene y el usuario decide con los resultados: aceptar, escribir un detector propio o dejar esa parte fuera.
- El tiempo y la memoria en Raspberry Pi 4 solo se darán por comprobados tras medirlos en ese equipo.

## 10. Pruebas

- **`MusicalKey`:** los 24 códigos de ida y vuelta, todas las notaciones, equivalentes, texto no válido y compatibilidad en los extremos 12 y 1.
- **Detector:** pulsos a 90, 120 y 174 BPM, aceptando doble o mitad; acordes de La menor y Do mayor; silencio; audio corto y largo; beats con 3 segundos de silencio inicial.
- **Etiquetas:** MP3, FLAC y M4A con BPM y tonalidad, y valores no válidos.
- **Base de datos:** migración desde la versión 5 con datos, prioridad de valores, cada fila de la tabla de sucesos, filtros, orden y vacíos al final.
- **Servidor:** la biblioteca existente se completa sin perder cues manuales ni duplicados descartados, las canciones nuevas pasan primero, un fallo del detector no saca la canción de la programación, y permisos y errores `422` de la API.
- **Panel:** filtrar por BPM y tonalidad, corregir con ×2 y volver al automático, de extremo a extremo.

## 11. Documentación y licencias

- `docs/library.md` explica los códigos, los filtros, el origen de los valores y sus límites de precisión.
- `THIRD-PARTY-LICENSES.txt` se actualiza con `deploy/notices.sh`, y `cargo deny check` debe pasar sin excepciones nuevas.
- No se usan libKeyFinder ni aubio, cuyas licencias GPL no admite `deny.toml`.
