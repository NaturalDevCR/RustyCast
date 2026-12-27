# Integración de RustyCast para Home Assistant: diseño

- **Fecha:** 2026-12-26
- **Estado:** aprobado el 2026-12-26
- **Base:** código de RustyCast 0.3.0 (`0d99921`)

## Repositorio

Propuesta: repositorio propio `NaturalDevCR/ha-rustycast`, licencia MIT, dominio `rustycast`. El diseño de RustyCast v0.1 ya lo preveía aparte, y HACS lo espera así. Se desarrolla primero en local; crear el repositorio en GitHub necesita un sí aparte.

Requiere Home Assistant 2026.10 o posterior. El cliente de la API va dentro de la integración, sin paquete en PyPI y sin dependencias extra.

Orden: primero los cambios de RustyCast (sección siguiente) y su versión nueva; después la integración, que exige esa versión y lo dice con claridad si el servidor es anterior.

## Cambios en RustyCast, en PR aparte

**Moods.** Un mood es un grupo de playlists que se elige con una sola acción.

- Cada playlist tiene una lista de moods, vacía al principio. Se edita en el panel.
- La estación recuerda su mood activo, también tras reiniciar. Sin mood activo todo funciona como hasta ahora.
- Con un mood activo se usan las playlists de ese mood y las que no tienen ninguno. Las de otros moods se saltan, también dentro de las ruedas horarias.
- El mood no toca el interruptor, el horario ni el peso de cada playlist. Al llegar la franja siguiente, el mismo mood usa las playlists de esa franja.
- Lo elegido a mano tiene prioridad: la cola, las peticiones y una playlist puesta por un tiempo suenan aunque sean de otro mood. Al terminar ese tiempo se vuelve al programa con el mood activo.
- Si un mood deja la estación sin nada que sonar, se ignora hasta que haya algo. Nunca causa silencio.
- El cambio se oye tras la canción actual.
- Panel: selector de mood en la estación.

**API,** todo compatible con `v1`:

| Cambio | Rol |
|---|---|
| `PUT /stations/{id}/mood` con `{"mood": "chill"}`, y `DELETE` para quitarlo | `operator` |
| `mood` (activo) y `moods` (disponibles) en el estado de la estación | |
| `PUT /stations/{id}/playlists/{playlist}/enabled` con `{"enabled": true}`. Hoy hay que reenviar la playlist completa y ser `manager` | `operator` |
| Evento `playlists`. Hoy sus cambios llegan mezclados con los de la cola | |
| Evento `presets`. Hoy no hay ninguno | |
| `name` del servidor en `hello`, y aviso al cambiarlo | |

`docs/integrations.md` se actualiza en el mismo PR.

## Comunicación

| Opción | Valoración |
|---|---|
| **WebSocket `/api/v1/events`** (propuesta) | Inmediato, envía el estado completo al conectar y solo necesita que Home Assistant llegue a RustyCast |
| Webhooks | Necesitan rol de administrador y que RustyCast llegue a Home Assistant; no cubren volumen ni oyentes |
| Consultas periódicas | Simple, pero lento y con tráfico inútil |

- `hello` reemplaza todo el estado; `station`, `station_removed` y `alerts` lo actualizan.
- Playlists y presets: se leen al conectar y tras su evento.
- Canción siguiente: se lee tras un evento `queue`, agrupando los eventos seguidos.
- Al cortarse la conexión, las entidades quedan no disponibles y se reintenta con espera creciente.
- Un 401 detiene los reintentos y pide una clave nueva. Es importante: RustyCast bloquea la dirección tras varios intentos fallidos.

## Configuración

- Manual: dirección y clave de API. Se valida con `GET /stations`, porque `/status` responde 200 también con una clave mala.
- Descubrimiento por mDNS (`_rustycast._tcp.local.`): lo anunciado basta (`id`, dirección y puerto). Solo se pide la clave.
- El `id` del servidor es el identificador único: evita duplicados y actualiza la dirección si cambia.
- Flujos para renovar la clave y para cambiar la dirección.
- Rol recomendado: `operator`. Con `viewer` todo queda en solo lectura.

## Entidades

Un dispositivo por servidor y uno por estación. Las estaciones nuevas aparecen solas y las eliminadas desaparecen.

**`media_player` por estación**

| Home Assistant | RustyCast |
|---|---|
| Reproducir / pausar | `resume` / `pause` |
| Siguiente | `skip` |
| Volumen | `volume`; afecta a todos los oyentes de la estación |
| Fuente | "Programa" o una playlist activa con pistas (`manual`) |
| Modo de sonido | Preset de la estación (`preset`) |
| Título, artista, álbum, posición | `now` |
| Carátula | La descarga Home Assistant con la clave; el navegador nunca la ve |

Estados: `playing`, `paused`, `idle` (nada que sonar), `buffering` (arrancando), `off` (detenida). En horario de cierre: `paused`, con un atributo que lo indica.

**Sonido propio de una playlist** (`playlist_sound`, desde 0.3.0): el modo de sonido sigue mostrando el preset de la estación, que es lo que el selector cambia. El preset de la playlist que suena aparece en un atributo aparte. Si alguien elige un modo mientras tanto, se oye enseguida, pero la playlist recupera su sonido con la pista siguiente; así funciona RustyCast.

**Moods y playlists, por estación**

- `select` de mood: los moods de la estación y "Sin mood". Solo existe si alguna playlist tiene moods.
- `switch` por playlist: la activa o la desactiva de forma permanente. Aparecen y desaparecen con las playlists.
- Poner una playlist en lugar del programa: fuente del reproductor (sin límite de tiempo) o la acción `rustycast.play_playlist` (con duración).

**Sensores**

- Por estación: oyentes, mood activo, playlist que suena, canción siguiente (prevista; puede cambiar) y problema (estación en silencio o detenida sin haberla pausado ni estar en horario de cierre).
- Por servidor: cantidad de alertas, con la lista en atributos.

**Reparaciones:** solo para problemas que persisten y que alguien debe resolver: carpeta de música no disponible, disco casi lleno, copia de seguridad fallida, puerto ocupado, proxy sin declarar y falta de la base de países. Desaparecen cuando RustyCast retira la alerta.

**Acciones**

| Acción | Campos |
|---|---|
| `rustycast.play_playlist` | playlist, duración opcional, `now` |
| `rustycast.set_mood` | mood, o vacío para quitarlo; `now` |

Todo cambio se oye tras la canción actual. Con `now: true` se salta la canción y se oye enseguida.

## Fuente de medios

Servidor, estación y salida (MP3, Opus, FLAC) en el explorador de medios. Cualquier reproductor de Home Assistant puede sonar una estación. Se usa siempre la dirección configurada, no la pública, para que funcione en la red local. Si Home Assistant se abre por HTTPS y RustyCast por HTTP, el navegador bloquea el audio; los demás reproductores no. Va explicado en el README.

Sin multiroom propio: el README remite a Snapcast.

## Fuera de alcance

Editar la cola, peticiones, biblioteca, estadísticas, administración, TTS y anuncios.

## Pruebas

1. `pytest-homeassistant-custom-component`: configuración, descubrimiento, clave caducada, reconexión, entidades, permisos, reparaciones, fuente de medios y traducciones, contra un servidor simulado.
2. Prueba real: RustyCast compilado localmente con audio generado y un contenedor de Home Assistant nuevo y desechable. No se toca ninguna instalación existente.
3. `ruff`, `mypy`, `hassfest` y la validación de HACS en CI. La de HACS necesita el repositorio en GitHub.
4. En RustyCast: pruebas del planificador con moods (horarios, ruedas, prioridad de lo manual, nunca silencio), de permisos y del panel.

Textos en inglés y español. README en inglés y neutral.
