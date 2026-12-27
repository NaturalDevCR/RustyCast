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

Playlists dinámicas, cambios en el AutoDJ o en el mezclador, escribir BPM o tonalidad en los archivos, editar la posición de los beats, mostrar compases y cambiar el tempo en lote.

## 2. Decisiones principales

| Decisión | Motivo |
|---|---|
| El motor de The J como detector, copiado a `rustycast-media` detrás de un módulo propio | Acierta más el tempo que `stratum-dsp`, empata en lo demás y es unas diez veces más rápido, según la medición de abajo. Es Rust, del mismo autor, que autorizó usarlo aquí bajo MIT, y solo necesita `rustfft` |
| Guardar por separado el valor manual, el de la etiqueta y el detectado | Corregir o reanalizar nunca destruye otro dato, y siempre se puede volver al automático |
| La etiqueta manda sobre la detección | Suele venir de un programa de DJ o de alguien que la revisó |
| La corrección va solo a la base de datos | Igual que los puntos de mezcla. No se modifican los archivos del usuario |
| Guardar los beats desde ahora, como puntos de tiempo y tempo | La fase 4 los necesita, y así no hay que reanalizar la biblioteca. Unos pocos puntos describen también un tempo que varía |

### Precisión medida

Medido por RustyCast el 2026-12-27, con el mismo audio para ambos motores y valores anotados por personas.

| Medida | The J 0.3 | `stratum-dsp` 2.2.0 |
|---|---|---|
| BPM a ±4 % | 67,2 % | 64,2 % |
| BPM, contando doble y mitad | 92,3 % | 88,0 % |
| Posición de los beats (F, ±70 ms) | 78,2 % | 78,1 % |
| Tonalidad exacta | 61,0 % | 64,6 % |
| Tonalidad exacta o compatible | 81,6 % | 84,3 % |
| Tiempo por canción de unos 4 minutos, en un Mac con Apple Silicon | 0,14 s | 1,36 s |

La ventaja de The J en BPM con doble y mitad es estadísticamente clara (p = 0,003). La de `stratum-dsp` en tonalidad no lo es (p = 0,28). Con precisión parecida deciden el tempo, la velocidad, la memoria y no depender de una biblioteca externa joven.

## 3. Arquitectura

```text
archivo ─ decodificar ─┬─ sonoridad, cues, forma de onda, huella   (ya existe)
                       └─ mono 12 kHz ─── detector ─ BPM, tonalidad, beats
etiquetas ─ BPM, tonalidad ──────────────────────────┐
corrección manual ───────────────────────────────────┴─ base de datos ─ API ─ panel
```

| Lugar | Cambio |
|---|---|
| `rustycast-media/src/key.rs` | Nuevo. Tipo `MusicalKey`: Camelot, lectura de otras notaciones y compatibilidad. Funciones puras |
| `rustycast-media/src/rhythm.rs` | Nuevo. Prepara el audio y entrega el resultado |
| `rustycast-media/src/rhythm/` | Nuevo. Motor de The J: `tempo.rs`, `harmony.rs` y `grid.rs`, con sus pruebas |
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
    /// Where the beats are, in seconds from the start of the file. Empty without a tempo.
    pub grid: Grid,
    /// How clearly the first beat of a bar stands out. At 0 it is a guess.
    pub bar_confidence: f32,
}

/// Increases when results change enough to analyze the library again.
pub const RHYTHM_VERSION: i64 = 1;
```

- **Entrada.** El motor trabaja en mono a 12 kHz y necesita la canción entera en memoria. La conversión ocurre bloque a bloque, para no guardar dos copias. Son unos 3 MB por minuto.
- **Duración.** Se analizan audios de 30 segundos a 10 minutos. Los jingles no tienen un tempo útil, y las sesiones largas tienen varios. Al pasar de 10 minutos se libera el búfer y se sigue con el resto del análisis.
- **Sin resultado.** Un BPM sin pulso o fuera de 20 a 300 se guarda como vacío. Una canción casi silenciosa no se envía al detector.
- **Beats.** `Grid` es una lista de puntos. Desde cada uno, los beats siguen a su tempo, y cada punto es el primer golpe de un compás de 4. Los tiempos cuentan desde el inicio del archivo, también con silencio inicial.
- **Límites conocidos.** El motor supone compases de 4 tiempos, así que falla más en valses y otros ritmos de 3. El error más común es la mitad o el doble del tempo, y por eso el panel tiene **÷2** y **×2**.
- **Fallos.** Un error o un `panic` del detector deja la canción sin BPM ni tonalidad y escribe un aviso en el registro. Nunca marca la canción como fallida ni la saca de la programación.

### Valores dudosos

Un valor detectado es dudoso cuando su confianza está por debajo de un umbral. Hay un umbral para el BPM y otro para la tonalidad, como constantes en `rhythm.rs`, según la medición de la sección 9. Los valores manuales y los de etiquetas nunca son dudosos.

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

La tabla nueva `track_rhythm` guarda por canción los puntos de la rejilla, pares de tiempo y tempo como `f32` en little-endian, y la confianza del compás. Está aparte para que las listas de la biblioteca no la lean.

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

## 9. Medición

Los dos motores se midieron antes de integrar ninguno, con dos colecciones públicas anotadas por personas: [Ballroom](https://github.com/CPJKU/BallroomAnnotations), 698 fragmentos de 30 segundos, para tempo y beats, y una parte de [FMAK](https://zenodo.org/records/12759100), 223 canciones completas de varios géneros, para la tonalidad. Ni el audio ni las anotaciones entran en el repositorio.

| Medida | Mínimo |
|---|---|
| BPM a ±4 %, contando doble y mitad | 85 % |
| Tonalidad exacta o compatible | 70 % |

- El motor copiado debe repetir los aciertos del original, con menos de un punto de diferencia.
- Los umbrales salen de esta medición. Con una confianza de tempo menor que 0,17 acierta el 57 %, y el resto el 94,8 %. Con una de tonalidad menor que 0,04 acierta el 65 %, y el resto el 86,6 %.
- Si no se alcanza un mínimo, el trabajo se detiene y el usuario decide con los resultados.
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
