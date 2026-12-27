# Módulo de descargas, fase 3: plan de implementación

**Objetivo:** pegar un enlace de Spotify o Deezer y que cada canción se busque en YouTube Music, se elija solo si es seguro que es la misma, y se ofrezca elegir a mano si no.

**Arquitectura:** dos lectores nuevos en `rustycast-downloads` (`spotify`, `deezer`), que no usan yt-dlp, y `matching`, que compara canciones sin red. El servidor busca dentro de la descarga, en el estado `matching`. El panel añade la pestaña **Por elegir**.

**Especificación:** [2026-12-26-downloader-module-design.md](../specs/2026-12-26-downloader-module-design.md), secciones 5, 6, 12 y 13. Criterio de éxito 2.

## Cambio respecto a la especificación

La sección 5 pedía un lector completo de Spotify mediante los accesos anónimos internos de su web. **No se hace:** exige sacar de la página una credencial de sesión y usarla contra una API interna que Spotify no ofrece a terceros. Se lee solo lo que sus páginas públicas muestran a cualquiera:

- `open.spotify.com/embed/…`: hasta 100 canciones de una lista, con título, artistas y duración;
- `open.spotify.com/playlist/…`: cuántas tiene en total, para decir "100 de 340 canciones".

Un álbum o una lista de hasta 100 canciones se lee completa. Deezer y YouTube no tienen ese límite.

## Restricciones globales

Las de la [fase 2](2026-12-27-downloader-phase-2-downloads.md).

## Decisiones

- Tipo de error nuevo, `outdated`: RustyCast ya no entiende Spotify o Deezer. Actualizar yt-dlp no lo arregla, y el texto lo dice.
- La búsqueda va dentro de cada descarga, no en la vista previa: una lista de 100 canciones se previsualiza en segundos.
- Primero YouTube Music, que cuesta 1 s y ninguna memoria. yt-dlp solo busca vídeos si allí no hay nada seguro.
- Mientras YouTube está bloqueado esperan también las canciones de Spotify y Deezer, porque se descargan de él.
- Si falla el lector al completar una canción (año, carátula, género), se descarga igual sin esos datos.
- Sin candidatos, la descarga falla con `no_match`. Desde el historial se puede responder con un enlace de YouTube.

## Tareas

- [x] **1. Lectores y comparación** (`link`, `spotify`, `deezer`, `matching`, `web`, `fake`). Pruebas con respuestas reducidas y con sitios falsos: enlaces, listas de varias páginas, lista incompleta, página cambiada, privada, parejas de títulos reales.
- [x] **2. Servidor**: vista previa, búsqueda, `needs_choice`, `POST /downloads/{id}/choose`. Pruebas: lista de Spotify con una segura, una dudosa y una sin resultado; elegir candidata, pegar enlace, permisos; bloqueo de YouTube.
- [x] **3. Panel**: pestaña **Por elegir** con contador también en el menú, escuchar cada candidata, pegar un enlace. Prueba de extremo a extremo.
- [x] **4. Documentación y prueba real** con pocas canciones.

## Prueba real (2026-12-27)

- Comparación con YouTube Music, sin descargar: 40 canciones de tres listas de Spotify y Deezer y de un álbum. Las 40 encontraron pareja segura, y las parejas son correctas.
- Imagen `latest`, ARM64, 512 MB sin memoria de intercambio, módulo instalado desde el panel: 5 canciones de un álbum y una canción de Spotify y de una lista de Deezer llegaron con nombres, álbum, año y carátula, y entraron en la playlist de la emisora.
- Sin comprobar: enlaces cortos (`spotify.link`, `link.deezer.com`) y una lista pública de más de 100 canciones con datos reales. Ambos casos están cubiertos con sitios falsos.
