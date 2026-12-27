# Módulo de descargas: especificación de diseño

- **Fecha:** 2026-12-26
- **Estado:** diseño aprobado el 2026-12-26; especificación pendiente de revisión
- **Versión:** la siguiente a 0.3, en una rama nueva desde `main`

## 1. Objetivo

Un módulo opcional que descarga música a la biblioteca con yt-dlp. Se pega un enlace o se escribe una búsqueda, se eligen canciones, formato y calidad, y los archivos llegan etiquetados y listos para sonar. No viene activo: un administrador lo instala desde el panel.

La referencia de funciones es [downtify](https://github.com/henriquesebastiao/downtify). Tiene licencia AGPL-3.0, así que no se copia ni se traduce código suyo. Vale la misma regla que con AzuraCast.

### Criterios de éxito

1. Un administrador instala el módulo, pega un enlace de YouTube y la canción suena en una estación, sin usar la consola.
2. Una playlist de Spotify o Deezer se descarga con las canciones correctas. Las dudosas esperan una decisión; no se baja otra canción en su lugar.
3. Descargar no provoca cortes en la transmisión, tampoco con 512 MB de memoria.
4. Cuando YouTube cambia, basta con pulsar **Actualizar**. Si la versión nueva no funciona, la anterior sigue disponible.
5. Sin instalar el módulo, RustyCast no descarga herramientas, no añade tareas de fondo y no muestra nada nuevo, salvo la página **Módulos**.

### Fuera de alcance

Letras, Soulseek, Deemix, vigilar artistas, descargar vídeo, cookies para otros sitios, actualizaciones automáticas y plugins de terceros.

## 2. Decisiones principales

| Decisión | Motivo |
|---|---|
| El código viaja en el binario, apagado. Se instalan las herramientas, no el código | Siempre es compatible con el servidor y no exige un sistema de plugins |
| RustyCast descarga las herramientas en su carpeta de datos | Funciona igual en Linux, Proxmox y Docker, y se actualiza sin cambiar la imagen |
| Actualizar siempre es una acción manual | Decisión del usuario. RustyCast solo avisa |
| QuickJS-ng como motor de JavaScript, en lugar de Deno | El servicio usa `MemoryDenyWriteExecute=true`, que bloquea el JIT de Deno. QuickJS no usa JIT y pesa menos de 3 MB |
| yt-dlp solo descarga; RustyCast convierte y etiqueta | Los argumentos de conversión son propios y se prueban sin red. Las etiquetas usan el código que ya existe |

## 3. Arquitectura

```text
panel ─ API ─ cola (SQLite) ─ trabajador ─┬─ fuente: leer enlace
                                          ├─ buscar coincidencia (Spotify, Deezer)
                                          ├─ yt-dlp ─ descargar
                                          ├─ FFmpeg ─ convertir
                                          └─ etiquetar ─ importar en la biblioteca
```

Un crate nuevo, `rustycast-downloads`, contiene lo que no depende de HTTP ni de la base de datos:

| Módulo | Responsabilidad |
|---|---|
| `link` | Reconocer enlaces y convertirlos en `(fuente, tipo, id)` |
| `tools` | Buscar versiones, descargar, verificar, probar y activar herramientas |
| `process` | Ejecutar programas con límites, progreso y cancelación |
| `ytdlp` | Construir argumentos, leer la salida y clasificar errores |
| `spotify`, `deezer` | Leer datos de canciones, álbumes y playlists |
| `matching` | Comparar una canción con los candidatos. Función pura |
| `convert` | Decidir entre copiar o convertir y construir los argumentos de FFmpeg |
| `cookies` | Validar, filtrar y guardar `cookies.txt` |

En `rustycast-server`, `downloads/` contiene la cola, el planificador de vigilancias y la importación. `http/api/downloads.rs` y `http/api/modules.rs` contienen la API. `rustycast-store` añade `v4.sql` y `downloads.rs`.

`rustycast-media`, `rustycast-engine` y `rustycast-scheduler` no cambian.

### Archivos

| Ruta | Contenido |
|---|---|
| `data/modules/downloader/tools/<herramienta>/<versión>/` | Versión activa y la anterior |
| `data/modules/downloader/cookies.txt` | Cookies, permisos `0600` |
| `data/cache/downloads/<id>/` | Archivos temporales de una descarga |

La versión activa se guarda en la tabla `setting`. Los respaldos contienen la base de datos, y por tanto la cola, el historial y las vigilancias, pero nunca cookies ni herramientas.

## 4. Módulo y herramientas

### Estados

`not_installed`, `installing`, `ready`, `broken`, `removing`.

- **Instalar** muestra antes qué se descarga, de dónde y cuánto ocupa: unos 100 MB comprimidos, o unos 40 MB si el sistema ya tiene FFmpeg. También indica que quien descarga responde de los derechos de la música y de las condiciones de cada servicio.
- Si falla cualquier paso, se borra lo descargado y el estado vuelve a `not_installed`.
- **`broken`:** la base de datos dice que está instalado, pero faltan herramientas o no arrancan. Ocurre al restaurar un respaldo en otro equipo. El panel ofrece **Reparar**, que repite la instalación.
- **Desinstalar** cancela las descargas en curso y borra herramientas, cookies y temporales. Conserva la música, el historial y las vigilancias, que quedan en pausa.

Sin el módulo en `ready`, las rutas de descargas responden `409` con el código `module_not_installed`.

### Origen de las herramientas

| Herramienta | Origen | Archivo en Linux |
|---|---|---|
| yt-dlp estable | `yt-dlp/yt-dlp` | `yt-dlp_linux.zip`, `yt-dlp_linux_aarch64.zip` |
| yt-dlp nightly | `yt-dlp/yt-dlp-nightly-builds` | los mismos |
| FFmpeg y ffprobe | `yt-dlp/FFmpeg-Builds`, etiqueta `latest` | `ffmpeg-master-latest-linux64-gpl.tar.xz`, `…-linuxarm64-…` |
| QuickJS-ng | `quickjs-ng/quickjs` | `qjs-linux-x86_64`, `qjs-linux-aarch64` |

Son releases de GitHub. Se usa el ZIP de yt-dlp porque el ejecutable de un solo archivo se descomprime en cada arranque.

Si `ffmpeg` y `ffprobe` están en el `PATH`, se usan esos y RustyCast no los actualiza. El panel lo indica. En macOS, solo para desarrollo, FFmpeg debe estar instalado en el sistema. Otras plataformas no pueden instalar el módulo.

FFmpeg es un programa GPL que se ejecuta por separado y se descarga de su origen. RustyCast no lo distribuye. `THIRD-PARTY.md` lo explica.

### Instalar o actualizar una herramienta

1. Leer la release y el SHA-256 de cada archivo en la API de GitHub.
2. Comprobar espacio libre, con la misma reserva de 500 MB que las subidas.
3. Descargar a una carpeta temporal, con límite de tamaño, y comprobar el SHA-256. Esto detecta descargas dañadas o alteradas en el camino, no un repositorio de origen comprometido.
4. Extraer solo archivos normales; de FFmpeg, solo `ffmpeg` y `ffprobe`. Se rechazan rutas absolutas, `..` y enlaces. Se hace en un proceso aparte, porque el archivo de FFmpeg necesita 256 MB de memoria y el sistema debe poder cerrarlo sin tocar la radio.
5. **Prueba básica, obligatoria:** yt-dlp y FFmpeg muestran su versión, FFmpeg convierte un tono y QuickJS ejecuta un script. Si la carpeta de datos está montada con `noexec`, el mensaje lo dice.
6. **Prueba de YouTube:** leer los formatos de un vídeo público conocido.
7. Activar, conservar la versión anterior y borrar las más antiguas.

La prueba de YouTube puede fallar por la dirección IP o por falta de cookies. Por eso:

- Al **instalar**, su fallo es un aviso y no impide terminar.
- Al **actualizar**, si falla no se activa la versión nueva. El panel muestra el error y permite **Activar de todas formas**.

Una descarga en curso termina con la versión con la que empezó. **Volver a la anterior** activa la versión conservada.

### Avisos de versiones

- Una consulta diaria, solo con el módulo instalado. El resultado aparece como distintivo en **Administración > Módulos**, visible para administradores. No genera una alerta, porque no es un fallo.
- yt-dlp y QuickJS avisan con cada versión nueva del canal elegido.
- FFmpeg se compila casi a diario, así que solo avisa cuando la versión instalada tiene más de 90 días.

## 5. Fuentes

| Fuente | Canción | Álbum | Playlist | Audio |
|---|---|---|---|---|
| YouTube, YouTube Music | sí | sí | sí | directo |
| SoundCloud | sí | sí | sí | directo |
| Spotify | sí | sí | sí | coincidencia en YouTube Music |
| Deezer | sí | sí | sí | coincidencia en YouTube Music |
| Búsqueda por texto | sí | no | no | YouTube Music, después YouTube |
| Otros sitios de yt-dlp | sí | según el sitio | según el sitio | directo |

Se admiten hasta 2000 canciones por enlace. Se omiten emisiones en directo y pistas de más de 4 horas.

### Enlaces

Los enlaces de fuentes conocidas nunca se pasan tal como llegan. Se extrae el identificador y se construye una dirección nueva. En enlaces cortos se siguen hasta 3 redirecciones, solo entre dominios de la lista.

### Spotify

> **Cambiado el 2026-12-27, en la fase 3:** el lector 1 no se hace, porque necesita usar una credencial de sesión de la web de Spotify contra una API interna. Solo existe el lector público, con hasta 100 canciones por lista. Ver el [plan de la fase 3](../plans/2026-12-27-downloader-phase-3-catalogues.md).

Sin cuenta ni claves. Hay dos lectores independientes:

1. **Completo:** la lista entera, por los accesos anónimos que usa la web de Spotify. No están documentados y pueden dejar de funcionar.
2. **Público:** la página `open.spotify.com/embed`, con unas 50-100 canciones.

Si falla el primero se usa el segundo, y el panel indica "100 de 340 canciones". Si fallan ambos, el error dice que Spotify cambió y que hace falta una versión nueva de RustyCast. Este lector es parte de RustyCast, así que actualizar yt-dlp no lo arregla.

### Deezer

API pública `api.deezer.com`, con paginación y listas completas.

### Otros sitios

Interruptor en **Módulos**, apagado al instalar y reservado a administradores. Solo admite `http` y `https`. Se resuelve el nombre y se rechaza si alguna dirección es privada, local o de enlace.

**Riesgo aceptado:** yt-dlp hace sus propias conexiones, de modo que un sitio externo puede redirigir hacia la red interna. RustyCast no puede impedirlo del todo. El interruptor muestra esta advertencia.

### Coincidencia de Spotify y Deezer

Se buscan primero canciones en YouTube Music y, si ninguna es segura, vídeos en YouTube. Antes de comparar se quitan mayúsculas, acentos, puntuación e invitados (`feat.`, `ft.`).

Una coincidencia es **segura** si cumple todo:

- el título normalizado es equivalente;
- comparte al menos un artista;
- coinciden las marcas de versión: en vivo, remix, acústico, instrumental, karaoke, cover, acelerado o ralentizado;
- la duración difiere 10 segundos o menos.

Entre varias seguras gana la de duración más cercana y, a igualdad, la de YouTube Music. Los candidatos con el título y un artista correctos, pero con otra versión o hasta 30 segundos de diferencia, se ofrecen para elegir a mano, hasta 5. Si no hay ninguno, la descarga falla con `no_match`. También se puede pegar un enlace de YouTube como respuesta.

Las etiquetas y la carátula vienen de Spotify o Deezer, no de YouTube.

## 6. Descargas

### Flujo

1. **Vista previa.** El servidor lee el enlace y muestra título, artista, duración y las canciones que ya están en la biblioteca. Esas aparecen sin marcar.
2. **Opciones.** Formato, calidad, carpeta, subcarpeta con el nombre del álbum o playlist, y playlist de estación opcional.
3. **Cola.** Cada canción es una descarga independiente dentro de un grupo.

"Ya está en la biblioteca" significa el mismo identificador de origen, o el mismo título y artista normalizados con una duración que difiere 5 segundos o menos. Solo se tienen en cuenta pistas que el usuario puede ver.

### Estados de una descarga

`queued`, `matching`, `needs_choice`, `downloading`, `converting`, `done`, `skipped`, `failed`, `cancelled`.

- Al reiniciar el servidor, lo que estaba en curso vuelve a `queued`.
- La cola se puede pausar entera. Cada descarga o grupo se puede cancelar o reintentar.
- Al borrar el historial antiguo se aplica `keep_days`, como al resto. Nunca se borran descargas pendientes.

### Formato y calidad

| Formato | Resultado |
|---|---|
| Original | Audio de la fuente sin convertir, en `.opus`, `.m4a`, `.mp3` u otro contenedor adecuado |
| MP3, M4A, Opus, OGG | 128, 192, 256 o 320 kbps |
| FLAC | Sin pérdida respecto a la fuente; no usa calidad |

- **Original** solo conserva códecs que RustyCast reproduce sin FFmpeg. Los demás se convierten a Opus 192. Así, desinstalar el módulo nunca deja música sin poder sonar.
- Si la fuente ya tiene el códec pedido y no supera la calidad elegida en más de un 10 %, se copia sin convertir.
- El panel explica que YouTube suele entregar unos 130-160 kbps y que elegir más calidad agranda el archivo sin mejorar el sonido.
- La primera vez aparece Original. Después se recuerdan formato, calidad, carpeta y subcarpeta de cada usuario.

### Archivo final

1. Comparar la duración obtenida con la esperada. Si faltan más de 3 segundos o más de un 10 %, según cuál de los dos límites sea mayor, cuenta como descarga dañada y se reintenta.
2. Escribir título, artista, álbum, género, año y carátula JPEG de hasta 1200 píxeles.
3. Mover el archivo a su carpeta como `Artista - Título.ext`, con `clean_name`, `free_name` y el mismo bloqueo que usan las subidas. Nunca se sobrescribe un archivo.
4. Importarlo, iniciar su análisis, guardar su origen y añadirlo a la playlist de estación.

En vídeos de YouTube sin datos musicales, `Artista - Título` se separa del nombre del vídeo y se quitan añadidos como `(Official Video)`. Si no se puede separar, el artista es el canal.

La playlist de destino debe tener pistas propias. Las que usan las pistas de otra playlist no se ofrecen.

### Errores

| Tipo | Reacción |
|---|---|
| `network` | 3 intentos, con espera creciente |
| `blocked`: demasiadas peticiones o "confirm you're not a bot" | La fuente se pausa 30 minutos. Las descargas siguen en cola |
| `needs_login`: edad o cuenta | Falla y sugiere cookies |
| `unavailable`: privado, borrado o bloqueado por país | Falla sin reintentos |
| `extractor`: yt-dlp no entiende la página | Falla y sugiere actualizar yt-dlp |
| `no_match`, `damaged`, `disk_full` | Falla con su explicación. `disk_full` pausa la cola |

Tras 3 fallos `extractor` seguidos, o 3 pausas `blocked` seguidas, aparece la alerta `DownloadsFailing`. Desaparece con la siguiente descarga correcta.

El panel muestra una explicación traducida y, en un desplegable, el mensaje original de yt-dlp sin rutas ni cookies.

## 7. Vigilar playlists

- Vale para playlists de cualquier fuente. Las de otros sitios solo puede crearlas un administrador.
- Intervalo de 6, 12 o 24 horas, o 7 días. Por defecto, 24 horas. También hay **Comprobar ahora**.
- Al crearla se elige bajar todo o solo lo que se añada después.
- Cada vigilancia guarda su formato, calidad, carpeta y playlist de estación.
- Solo añade. Una canción que sale de la playlist original permanece en la biblioteca.
- Recuerda cada canción vista. Lo que se borra de la biblioteca no vuelve a descargarse.
- Si la canción ya está en la biblioteca, no se descarga y se añade a la playlist de estación elegida.
- Una lista vacía o ilegible cuenta como error y no cambia nada.
- Si Spotify solo entrega la parte pública, la vigilancia se marca como **incompleta**: las canciones nuevas suelen estar al final y podrían no verse.
- Las coincidencias dudosas quedan en `needs_choice`, con un contador en el menú.

Actúa con los permisos de quien la creó. Si esa persona ya no existe, deja de ser gerente o pierde el acceso a la carpeta o a la estación, la vigilancia se pausa y muestra el motivo. Un administrador puede hacerse cargo de ella.

Con una playlist de estación como destino, la música nueva puede sonar sin que nadie la revise. El formulario lo dice.

## 8. Cookies

- Se sube o se pega un archivo en formato Netscape, de hasta 1 MB. Otros formatos se rechazan con una explicación.
- Solo se guardan cookies de `youtube.com` y `soundcloud.com`. Las demás se descartan antes de escribir en disco, incluidas las de `google.com`, porque dan acceso a toda la cuenta de Google.
- Nunca se devuelven por la API ni aparecen en registros, auditoría o errores. El panel muestra sitios, fecha de carga, caducidad y estado: sin probar, funcionan o rechazadas. Hay botones **Probar** y **Borrar**. La prueba solo existe para YouTube.
- Cada ejecución usa una copia privada y solo con las cookies de su sitio. YouTube renueva las cookies, así que, si la ejecución termina bien y el archivo guardado no cambió entretanto, se guarda la copia renovada.
- El panel advierte de que YouTube puede bloquear la cuenta, temporal o permanentemente, recomienda una cuenta secundaria y explica cómo exportar desde una ventana privada que después se cierra.

## 9. Permisos

| Acción | Rol |
|---|---|
| Descargar, elegir coincidencias y gestionar vigilancias | Gerente |
| Descargar o vigilar otros sitios | Administrador, con el interruptor activo |
| Instalar, actualizar, configurar y desinstalar | Administrador |
| Cookies | Administrador |

- Un gerente limitado a ciertas estaciones solo usa y ve descargas en carpetas permitidas, con las mismas comprobaciones que las subidas (`auth.target`, `auth.folder`), y solo elige playlists de sus estaciones.
- Las API keys siguen los mismos roles. Sin usuario, no tienen preferencias guardadas y deben enviar todas las opciones.
- La auditoría registra instalar, actualizar, volver atrás, desinstalar, cambiar cookies o ajustes, y crear o borrar vigilancias.

## 10. Proteger la radio

- Una descarga a la vez por defecto, ajustable de 1 a 4, y 3 segundos entre descargas, ajustable de 0 a 300.
- yt-dlp y FFmpeg se ejecutan con la prioridad de CPU más baja. FFmpeg usa un solo hilo.
- En Linux, sus procesos reciben `oom_score_adj` 1000, de modo que el sistema los cierra antes que la radio. El servicio de systemd añade `OOMPolicy=continue`; sin eso, systemd detiene el servicio entero cuando el sistema cierra uno de sus procesos. `rustycast-update` ya reemplaza el archivo del servicio, así que las instalaciones existentes lo reciben al actualizar.
- Cada programa tiene su propio grupo de procesos, límite de tiempo total y límite sin progreso. Cancelar o detener el servidor cierra el grupo entero.
- Se comprueba el espacio libre antes de cada descarga, con la reserva de 500 MB.

### Ejecución de yt-dlp

Sin shell, con argumentos separados y la dirección después de `--`. Entorno vacío, salvo lo necesario y las variables de proxy. Siempre con `--ignore-config`, sin plugins, sin componentes remotos, con QuickJS como único motor y con límite de tamaño.

## 11. Datos

Migración `v4.sql`:

| Tabla | Contenido |
|---|---|
| `download_batch` | Enlace, título, fuente, opciones, usuario, vigilancia y fecha |
| `download` | Grupo, posición, estado, origen, metadatos, coincidencia o candidatos, pista, tipo de error, mensaje, intentos y fechas |
| `track_source` | Pista, fuente e identificador. Sobrevive al borrado del historial y desaparece con la pista |
| `watch` | Enlace, título, opciones, intervalo, dueño, última y próxima comprobación, estado y motivo |
| `watch_item` | Vigilancia e identificador de cada canción vista |
| `download_preference` | Últimas opciones de cada usuario |

Los ajustes del módulo van en `setting`: estado, versiones, canal, descargas simultáneas, espera y otros sitios.

## 12. API

En `/api/v1`, descrita con OpenAPI esté o no instalado el módulo.

| Ruta | Uso |
|---|---|
| `GET /modules/downloader` | Estado, versiones, avisos y ajustes |
| `POST`, `DELETE /modules/downloader` | Instalar o reparar; desinstalar |
| `PATCH /modules/downloader` | Cambiar ajustes |
| `POST /modules/downloader/check` | Buscar versiones ahora |
| `POST /modules/downloader/tools/{tool}/update`, `…/activate`, `…/rollback` | Actualizar, activar pese a la prueba de YouTube o volver atrás |
| `PUT`, `DELETE /modules/downloader/cookies` | Cargar y borrar. Su estado forma parte del módulo |
| `POST /modules/downloader/cookies/test` | Probar las de YouTube |
| `POST /downloads/preview` | Leer un enlace o buscar |
| `GET`, `POST /downloads` | Lista y crear |
| `POST /downloads/pause`, `/downloads/resume` | Pausar y reanudar la cola |
| `POST /downloads/{id}/cancel`, `/retry`, `/choose` | Acciones sobre una descarga |
| `POST /downloads/batches/{id}/cancel`, `/retry` | Acciones sobre un grupo |
| `GET`, `POST /downloads/watches` | Lista y crear |
| `PATCH`, `DELETE /downloads/watches/{id}` | Editar, pausar y borrar |
| `POST /downloads/watches/{id}/check` | Comprobar ahora |

Instalar, actualizar y leer un enlace pueden tardar. Los dos primeros responden `202` y su avance llega por eventos. La vista previa tiene un límite de 60 segundos; si una lista larga lo supera, entrega un error que lo explica.

El WebSocket añade `module`, solo para administradores, y `downloads`. El progreso se envía como máximo dos veces por segundo y solo a quien puede ver esa descarga.

## 13. Panel

- **Administración > Módulos:** tarjeta del descargador con instalar, versiones, actualizar, volver atrás, canal, ajustes, cookies y desinstalar.
- **Descargas**, en el menú principal junto a Biblioteca, visible para gerentes con el módulo instalado:
  - caja para enlace o búsqueda, y vista previa con casillas;
  - pestañas **Cola**, **Por elegir**, **Historial** y **Vigiladas**.
- Todo en inglés y español, utilizable en teléfonos y con teclado.
- Documentación en `docs/downloads.md`, y menciones en README, instalación y `THIRD-PARTY.md`.

## 14. Pruebas

- **Puras:** enlaces válidos y maliciosos, coincidencias, cookies, clasificación de errores, argumentos de yt-dlp y FFmpeg, y decisión entre copiar y convertir.
- **Fuentes:** respuestas guardadas de Spotify y Deezer, incluida la caída de la lista completa a la pública.
- **Herramientas:** servidor local con releases falsas: SHA-256 incorrecto, archivo cortado, rutas peligrosas, prueba fallida, volver atrás y falta de espacio.
- **Cola:** un yt-dlp falso que simula progreso, cada error, bloqueo y cancelación. Reinicio a mitad de una descarga.
- **Permisos:** cada ruta con cada rol, gerentes limitados, y vigilancias cuyo dueño pierde el acceso.
- **Servicio:** yt-dlp, FFmpeg y QuickJS reales con las restricciones de `rustycast.service`, en x86-64 y ARM64.
- **Panel:** instalar, descargar, elegir coincidencia y crear una vigilancia, de extremo a extremo.
- **Manual antes de publicar:** descargas reales de cada fuente, en Docker y Proxmox, con una estación sonando y 512 MB de memoria.

La CI no depende de YouTube, Spotify ni Deezer.

## 15. Fases

Cada fase tiene su propio plan y termina con algo utilizable.

| Fase | Contenido | Termina cuando |
|---|---|---|
| 1. Módulo | Comprobaciones previas, instalar, actualizar, volver atrás, desinstalar y cookies | Un administrador gestiona las herramientas desde el panel en Linux y Docker |
| 2. Descargas | YouTube, SoundCloud, otros sitios, búsqueda, formatos, cola y página | Se cumplen los criterios de éxito 1 y 3 |
| 3. Spotify y Deezer | Lectores, coincidencia y elección a mano | Se cumple el criterio de éxito 2 |
| 4. Vigilancias | Planificador, permisos y pestaña | Una canción añadida a una playlist llega sola a la estación |

## 16. Por comprobar

| Duda | Cuándo | Si falla |
|---|---|---|
| yt-dlp, FFmpeg y QuickJS funcionan con `MemoryDenyWriteExecute`, `SystemCallFilter` y el resto de restricciones | Primera tarea de la fase 1 | Se detiene la fase y se decide de nuevo. No se relajan las restricciones sin consultarlo |
| QuickJS resuelve los retos de YouTube en un tiempo aceptable en ARM64 | Primera tarea de la fase 1 | Se mide y se decide si hace falta otro motor |
| Memoria que usa yt-dlp con 512 MB | Fase 2 | Se documenta un mínimo mayor |
| La búsqueda de YouTube Music mediante yt-dlp devuelve artista y duración sin abrir cada resultado | Primera tarea de la fase 3 | Cliente de búsqueda propio en Rust |
| Acceso anónimo a listas completas de Spotify | Fase 3 | Queda la parte pública, con su aviso |

### Herramientas con las restricciones del servicio (2026-12-26)

`deploy/linux/check-tools.sh` terminó bien en ARM64: contenedor `debian:trixie` privilegiado con systemd 257, kernel 7.0.12-linuxkit, sobre Docker en un Mac. No se relajó ninguna restricción; al servicio solo se añadió `OOMPolicy=continue`.

| Herramienta | Versión | Resultado |
|---|---|---|
| yt-dlp (`yt-dlp_linux_aarch64.zip`, yt-dlp-ejs 0.9.0) | 2026.12.12 | Funciona |
| FFmpeg y ffprobe (etiqueta `latest`) | N-130785-g19653953bc-20261225 | Convierte un tono a Opus, MP3, AAC, Vorbis y FLAC |
| QuickJS (quickjs-ng) | 0.19.0 | Ejecuta un script y resuelve los retos de YouTube |

- Con un video de prueba y `--simulate`, yt-dlp tardó **8 segundos** en total, con los retos de JavaScript incluidos, y eligió el formato 251 (Opus, 106 kbps). No hubo avisos ni errores. Tras varias consultas seguidas desde la misma red, una de ellas recibió «confirm you’re not a bot»; no se intentó evitarlo.
- La unidad usó 5,1 s de CPU y llegó a un máximo de 348,8 MB de memoria en toda la prueba (versiones, conversiones y consulta). No es la medida de memoria de la fase 2.
- Dentro del contenedor las restricciones sí se aplican: en una unidad igual se comprobó `NoNewPrivs`, filtro de llamadas al sistema activo, solo `CAP_NET_BIND_SERVICE`, memoria de escritura y ejecución denegada, `unshare` denegado, `/usr` de solo lectura y `/home` y `/root` inaccesibles.
- **`releases/latest` de `yt-dlp/FFmpeg-Builds` no sirve.** Ese día devolvía una release fechada (`autobuild-2026-12-26-18-48`) con otros nombres de archivo, y la descarga daba 404. Los nombres de la sección 4 están en la etiqueta `latest`: hay que pedir `releases/tags/latest` (API) o `releases/download/latest/…`. El plan de la fase 1 ya lo tiene en cuenta.

- El modo `youtube` solo termina bien si yt-dlp dice que QuickJS resolvió los retos. Con un motor roto, yt-dlp avisa, elige igualmente el formato 251 y sale con 0.
- La etiqueta `latest` de FFmpeg se vuelve a subir en cada compilación diaria. Durante ese rato (ese día, sobre las 19:00 UTC, más de un minuto) la descarga da 404.

**Sin verificar:**

- x86-64: falta lanzar a mano el trabajo `tools` de la CI, que además no consulta YouTube.
- Un equipo ARM64 físico y modesto (por ejemplo, una Raspberry Pi) y una instalación sin contenedor. Los 8 segundos son de un Mac.
- Una descarga real con conversión: la prueba de YouTube solo simula.
