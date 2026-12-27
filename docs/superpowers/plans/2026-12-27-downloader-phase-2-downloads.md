# Módulo de descargas, fase 2: plan de implementación

**Objetivo:** pegar un enlace de YouTube, SoundCloud u otro sitio, o escribir una búsqueda, y que las canciones elegidas lleguen a la biblioteca etiquetadas y listas para sonar.

**Estado:** en curso desde el 2026-12-27.

**Arquitectura:** `rustycast-downloads` reconoce enlaces, lee listas, descarga y convierte, sin saber de HTTP ni de la base de datos. `rustycast-store` guarda la cola. `rustycast-server` la recorre con hilos que solo existen mientras hay trabajo, importa el resultado y lo ofrece por la API. El panel añade la página **Descargas**.

**Especificación:** [2026-12-26-downloader-module-design.md](../specs/2026-12-26-downloader-module-design.md), secciones 5, 6, 9, 10, 11, 12 y 13.

## Restricciones globales

- No copiar ni traducir código de downtify: AGPL-3.0.
- No relajar `deploy/linux/rustycast.service`.
- Las cookies nunca aparecen en respuestas, registros, auditoría o errores. Toda ejecución con cookies informa de sus errores mediante `check::instead_of`.
- La CI no consulta YouTube, SoundCloud, Spotify ni Deezer.
- Sin el módulo instalado no hay hilos, ni red, ni página nueva.
- `unsafe_code = "deny"`. Todo texto del panel, en inglés y español.

## Hallazgos que condicionan el plan (2026-12-27, yt-dlp 2026.12.12)

| Hallazgo | Consecuencia |
|---|---|
| La búsqueda de YouTube Music mediante yt-dlp solo devuelve título e identificador | Buscador propio, `ytmusic`, como preveía la sección 16 de la especificación. Pide a la misma API que usa la web, sin cuenta: artista, álbum y duración en 1 s |
| `ytsearchN:` sí devuelve canal y duración | YouTube se busca con yt-dlp |
| `--flat-playlist --print '%(.{…})j'` da una línea JSON por canción, también para un solo vídeo | No hace falta `-J`, que ocupa megabytes con los formatos |
| Las listas de SoundCloud no dan títulos, solo direcciones | El título provisional sale de la dirección; el real llega al descargar |
| `--print before_dl:…` junto con `--progress --newline` envía datos y avance por la salida estándar | Una sola ejecución por canción lee los metadatos y descarga |
| Un vídeo de YouTube cuesta unos 350 MB durante 6-8 s; leer una lista no usa QuickJS | `Memory::need(YOUTUBE)` solo antes de abrir un vídeo |

## Decisiones

- **Vista previa guardada en el servidor.** `POST /downloads/preview` devuelve un identificador; `POST /downloads` lo envía con los números de las canciones elegidas. Así ninguna dirección llega dos veces del cliente. Se guardan en memoria 1 hora y como mucho 20.
- **Reserva de herramientas.** `Module::reserve()` da un `Reserved` con el `Toolbox`. Mientras viva, `keep_known` no borra sus versiones y desinstalar espera a que termine tras cancelar las descargas.
- **Hilos.** `queue::wake` arranca hasta `parallel` hilos `rc-download`. Cada uno termina cuando no queda nada pendiente.
- **Visibilidad.** Una descarga se ve si se puede usar su carpeta, con la misma regla SQL que las pistas.
- **Tablas `watch`:** van en la fase 4, en `v5.sql`. Quien use `main` entre fases no pierde la migración.
- **Tipos de error añadidos:** `memory` (se reintenta como `network`) y `too_long`.

## Archivos

| Archivo | Responsabilidad |
|---|---|
| `crates/rustycast-downloads/src/link.rs` | Texto → `Target`. Direcciones canónicas. Enlaces cortos. Direcciones privadas |
| `crates/rustycast-downloads/src/song.rs` | `Song`, `Listing`, y limpiar nombres de vídeo |
| `crates/rustycast-downloads/src/failure.rs` | `Failure { kind, message }` y clasificación de lo que dice yt-dlp |
| `crates/rustycast-downloads/src/ytmusic.rs` | Buscar canciones en YouTube Music |
| `crates/rustycast-downloads/src/ytdlp.rs` | Leer listas y descargar |
| `crates/rustycast-downloads/src/convert.rs` | Medir con ffprobe, decidir copiar o convertir, ejecutar FFmpeg |
| `crates/rustycast-store/src/v4.sql`, `downloads.rs` | Tablas y consultas |
| `crates/rustycast-server/src/downloads/{preview,queue,import}.rs` | Vista previa, cola e importación |
| `crates/rustycast-server/src/http/api/downloads.rs` | Rutas |
| `web/src/pages/Downloads.svelte`, `web/src/pages/downloads/*` | Página |

## Tareas

Cada una termina con sus pruebas en verde y un commit.

- [x] **1. Enlaces, canciones y errores** (`link`, `song`, `failure`). Pruebas: enlaces de cada tipo, con parámetros de sobra, sin esquema, maliciosos (`youtube.com.evil.com`, usuario en la dirección, `file://`), direcciones privadas IPv4 e IPv6, títulos de vídeo reales y mensajes reales de yt-dlp.
- [x] **2. Leer y descargar** (`ytmusic`, `ytdlp`, `convert`, `fake`). El yt-dlp falso entiende las mismas opciones y crea un tono con el FFmpeg del sistema. Pruebas: respuesta reducida guardada de YouTube Music; lista, avance, cancelación y cada error; tabla de copiar o convertir; conversiones reales leídas por `rustycast-media`.
- [x] **3. Cola en la base de datos** (`v4.sql`, `downloads.rs`). Pruebas: orden, reinicio, visibilidad por carpeta, historial que caduca sin tocar lo pendiente, origen que desaparece con la pista.
- [x] **4. Reservar herramientas y ajustes** (`downloads.rs`, `jobs.rs`). Pruebas: actualizar y desinstalar con una descarga en curso.
- [x] **5. Vista previa, cola e importación** en el servidor. Pruebas con herramientas falsas: cada formato, cada error, bloqueo y pausa de la fuente, cancelar, reiniciar a mitad, disco lleno, playlist de estación, alerta `DownloadsFailing`.
- [x] **6. API, eventos y permisos.** Pruebas: cada ruta con cada rol, gerente limitado, otros sitios solo para administradores, API key sin preferencias, vista previa ajena.
- [x] **7. Página Descargas y ajustes en Módulos.** Textos en los dos idiomas, teléfono, teclado, prueba de extremo a extremo.
- [x] **8. Documentación y prueba real:** descargas de verdad con una estación sonando y 512 MB de memoria en Docker.

## Prueba real (2026-12-27)

Imagen `latest` en ARM64 con 512 MB de memoria y sin swap, una estación sonando y el FFmpeg del módulo:

- Seis canciones de YouTube, en original y en MP3 a 192 kbps, con nombres, álbum, año y carátula. Entre 12 y 15 s cada una, con la pausa de 3 s.
- Uso máximo observado del contenedor: 472 MB. Ningún programa terminado por falta de memoria.
- La radio, grabada 60 s durante las descargas, no tuvo cortes ni silencios.
- Tras reiniciar el contenedor, la cola y las opciones siguen ahí.
