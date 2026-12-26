# RustyCast v0.1: especificación de diseño

- **Fecha:** 2026-12-26
- **Estado:** aprobado el 2026-12-26; ampliado el mismo día con transmisión en línea
- **Licencia del proyecto:** MIT

## 1. Objetivo

RustyCast es un servidor de radio multi-estación para uso privado: hoteles, bares, restaurantes, spas y similares. El uso principal es interno, pero también debe poder transmitir por internet detrás de un proxy inverso; de ahí las reglas por país e IP. Un solo binario en Rust se encarga de la biblioteca musical, la programación, el procesamiento de audio, la transmisión y el panel web.

AzuraCast es la referencia de funciones, no de código. AzuraCast tiene licencia AGPL-3.0, así que no se copia ni se traduce código suyo.

### Criterios de éxito

1. Una persona sin conocimientos de audio instala RustyCast, sube música y tiene una estación sonando desde el panel, sin editar archivos.
2. Una estación funciona 24 horas seguidas sin cortes audibles.
3. Los ajustes de DSP se oyen en vivo sin interrumpir la transmisión.
4. Las reglas de IP y país se aplican a cualquier vía de escucha.

### Objetivos de rendimiento

Son metas por comprobar, no resultados:

- Raspberry Pi 4: 4 estaciones con DSP completo y una salida MP3 cada una, con menos del 50 % de la CPU total.
- Menos de 150 MB de memoria residente con esas 4 estaciones.
- Comparación publicada con AzuraCast, en el mismo equipo y con carga equivalente. No se afirmará que RustyCast es más ligero hasta tener esa medición.

### Fuera de v0.1

DJ en vivo, salida AAC, podcasts, relays, almacenamiento S3/SFTP/Dropbox, salida por tarjeta de sonido, TLS nativo y plugins DSP de terceros.

## 2. Arquitectura

Un proceso, una base de datos SQLite y una carpeta de datos.

| Crate | Responsabilidad | Depende de |
|---|---|---|
| `rustycast-dsp` | Procesamiento de audio puro: sin E/S, sin asignaciones en el camino de audio | nada interno |
| `rustycast-media` | Decodificar, leer y escribir etiquetas, analizar sonoridad, cues y huellas | `dsp` |
| `rustycast-scheduler` | Decidir qué suena: función determinista de reglas, historial, reloj y semilla | nada interno |
| `rustycast-engine` | Ejecutar estaciones: reproducir, mezclar, codificar y distribuir | `dsp`, `media` |
| `rustycast-store` | SQLite, migraciones y repositorios | nada interno |
| `rustycast-server` | HTTP, API, autenticación, acceso, webhooks, mDNS y CLI | todos |
| `web/` | Panel y páginas públicas en Svelte, embebidos en el binario | API |

El motor pide la siguiente pista mediante una interfaz; no conoce la base de datos ni el planificador. Así cada parte se prueba por separado.

### Hilos

- Cada estación tiene un hilo de audio propio, con ritmo marcado por un reloj monotónico.
- La red corre en Tokio.
- El análisis de archivos corre en un grupo de hilos de baja prioridad con límite configurable, para no afectar al audio.
- El hilo de audio nunca espera a la red, al disco ni a la base de datos. La pista siguiente se abre y se decodifica por adelantado.

## 3. Audio

Formato interno: 48 kHz, estéreo, `f32`.

```text
pista A ─ decodificar ─ remuestrear ─ ganancia ─┐
                                                ├─ crossfade ─ DSP ─┬─ MP3 ── HTTP y HLS
pista B ─ decodificar ─ remuestrear ─ ganancia ─┘                   ├─ Opus ─ HTTP
                                                                    ├─ FLAC ─ HTTP
                                                                    └─ PCM ── TCP
```

Cada combinación de formato y bitrate se codifica una sola vez, con independencia del número de oyentes. HLS reutiliza el codificador MP3 del mismo bitrate.

### Entrada

- Nativo: MP3, FLAC, WAV, AIFF, ALAC, Ogg Vorbis, Opus y AAC-LC.
- Con ffmpeg instalado: WMA, HE-AAC y otros. ffmpeg se ejecuta sin shell, con límite de tiempo. Sin ffmpeg, el panel explica por qué el archivo no se puede usar.

### Normalización

1. **Por pista:** análisis EBU R128 previo. La ganancia se calcula hacia un objetivo por estación, −16 LUFS de fábrica, y se aplica al vuelo. El archivo original nunca se modifica.
2. **En vivo:** un AGC lento corrige lo que quede y cubre pistas todavía sin analizar.

### Auto-cue

El análisis calcula inicio, fin y punto de mezcla según la sonoridad relativa de la pista. Los valores iniciales de los umbrales son −40 LU para silencio y −8 LU para el comienzo de la mezcla, ajustables por estación.

- Los valores manuales tienen prioridad y un reanálisis no los sobrescribe.
- La forma de onda se genera en el mismo análisis.
- Los jingles pueden excluirse del crossfade.

### Cadena DSP

En este orden, cada etapa con interruptor propio:

1. Filtro pasa-altos.
2. AGC.
3. Ecualizador paramétrico de 10 bandas (campana, shelf, notch).
4. Compresor multibanda de 4 bandas.
5. Ancho estéreo, con graves en mono opcional.
6. Limitador true-peak con anticipación, −1 dBTP de fábrica.

El limitador permanece activo aunque se use el bypass A/B, para evitar saltos de nivel peligrosos. Los cambios de parámetros se suavizan para que no haya clics. Los medidores informan nivel, sonoridad y reducción de ganancia.

Presets de fábrica: Neutro, Bar, Lobby, Restaurante y Spa. Se pueden crear presets propios y cambiarlos por horario.

## 4. Transmisión

| Vía | Formato | Uso |
|---|---|---|
| `/listen/{estacion}/{salida}` | MP3, Opus, FLAC | Reproductores, TVs, apps |
| `/hls/{estacion}/live.m3u8` | Segmentos MP3 | Redes inestables |
| `tcp://host:puerto` | PCM s16le, 48 kHz, estéreo | Snapcast |
| `/listen/{estacion}.m3u`, `.pls` | Lista | Reproductores antiguos |

- Las salidas MP3 incluyen metadatos ICY cuando el cliente los pide.
- Un oyente lento pierde datos o se desconecta; nunca frena a los demás.
- Si no hay pista disponible, la estación transmite silencio y genera una alerta. No corta la conexión.

**HLS.** Usa segmentos MP3 con marca de tiempo ID3 (*Packed Audio*). La compatibilidad con Safari está por confirmar y se prueba en la fase 1. Si falla, la alternativa es MP3 dentro de MPEG-TS. HLS añade varios segundos de retraso.

**PCM para Snapcast.** Snapserver se conecta como cliente TCP:

```ini
source = tcp://IP_RUSTYCAST:PUERTO?name=Lobby&mode=client
```

El puerto no tiene autenticación. Viene apagado y exige una lista de IP permitidas para activarse. El panel muestra la línea lista para copiar.

## 5. Programación

### Playlists

Una playlist contiene pistas asignadas a mano o carpetas vinculadas. Orden: aleatorio ponderado, barajado o secuencial. Tipos:

- **Rotación:** con peso.
- **Programada:** días y horas, con cruce de medianoche.
- **Cada N canciones** o **cada N minutos**.
- **Minuto fijo de cada hora.**

**Clockwheels.** Una secuencia de pasos, cada uno con una playlist y una cantidad de pistas; por ejemplo, 3 canciones, 1 promo, 2 canciones. Un paso también puede consumir la cola de peticiones. Los clockwheels se programan como una playlist y no se anidan.

### Orden de decisión

1. Horario de cierre: la pista actual baja con un fundido y queda silencio.
2. Minuto fijo de la hora.
3. Cada N canciones o minutos.
4. Pistas que el operador puso en la cola a mano.
5. Peticiones aprobadas, si el horario las permite.
6. Playlist elegida a mano desde el panel o la API, hasta la hora indicada o hasta cancelarla.
7. Playlist o clockwheel programado; gana la prioridad mayor.
8. Rotación general.

Un elemento que llega a su hora espera al final de la pista actual, salvo que tenga marcada la opción de interrumpir. Cambiar horarios o reglas vuelve a validar la cola ya calculada. Cada estación tiene su zona horaria; en los cambios de hora, un minuto fijo no se repite.

### Anti-repetición

Ventanas independientes para pista, artista y título, por estación. Si ninguna pista cumple, se relajan en este orden: artista, título y pista. La cola indica cuándo se relajó una regla. Los jingles y promos quedan exentos.

### Peticiones

- Página pública por estación, con búsqueda y código QR.
- Solo aparecen pistas de playlists que aceptan peticiones.
- Límites por dispositivo (cookie) y por IP. El límite por IP es más alto, porque en un hotel muchos huéspedes comparten una IP.
- Aprobación manual opcional, tamaño máximo de cola y bloqueo por horario.
- La anti-repetición también se aplica a las peticiones y el motivo del rechazo se muestra al usuario.

## 6. Biblioteca

- Subida por arrastre, reanudable, con carpetas, mover, renombrar y acciones en lote.
- Detección automática de cambios en disco y reescaneo periódico.
- Si la carpeta de música aparece vacía o desmontada, no se borra nada de la base de datos y se genera una alerta.
- Edición de etiquetas y carátula. Las etiquetas que RustyCast no maneja se conservan.
- Búsqueda de texto completo por título, artista, álbum y género.
- Una biblioteca compartida; las playlists determinan qué usa cada estación.

**Archivos duplicados.** Coincidencia exacta por hash de contenido y coincidencia sonora por huella Chromaprint, calculada localmente. RustyCast avisa y propone cuál conservar, pero nunca borra por su cuenta.

Los archivos borrados pasan a una papelera durante 30 días.

## 7. Acceso y seguridad

### Reglas de escucha

Cada estación, sus páginas públicas y el panel tienen su propia política. Orden de evaluación:

1. Obtener la IP real. `X-Forwarded-For` solo se acepta desde proxies declarados.
2. IP en la lista de bloqueo: rechazar.
3. IP en la lista permitida: aceptar.
4. Modo exclusivo activo: rechazar, porque la IP no está en la lista permitida.
5. IP privada: aceptar, porque no tiene país.
6. Reglas de país. Un país desconocido se rechaza si existe una lista de países permitidos.

Con el modo exclusivo solo entran las IP de la lista permitida. Sin él, la lista funciona como excepción a las reglas de país; por ejemplo, permitir un país y además la IP de una oficina en el extranjero.

La política cubre HTTP, HLS, API pública, peticiones, carátulas y WebSocket. El puerto PCM usa siempre su propia lista de IP. Al guardar cambios, las conexiones ya abiertas se vuelven a evaluar y se cierran si corresponde; en HLS se aplica en la siguiente descarga.

RustyCast no guarda una regla del panel que deje fuera a quien la edita. `rustycast access reset` recupera el acceso desde el servidor.

La base GeoIP es un archivo MMDB. El administrador elige descargar DB-IP Lite o cargar un archivo MaxMind. Mientras haya reglas de país sin base disponible, las IP públicas afectadas se rechazan y se genera una alerta.

También se puede exigir un token en la URL de una estación.

### Usuarios

| Rol | Puede |
|---|---|
| Administrador | Todo: usuarios, acceso, webhooks, respaldos |
| Gerente | Estaciones asignadas: biblioteca, playlists, DSP, horarios |
| Operador | Estaciones asignadas: saltar, detener, iniciar, moderar peticiones |

- Contraseñas con Argon2id, sesiones en cookie `HttpOnly` y `SameSite`, protección CSRF y límite de intentos.
- El primer administrador se crea con un código de un solo uso mostrado en la consola del servidor.
- API keys con permisos y estaciones limitadas; solo se guarda su hash.
- Registro de auditoría de cambios administrativos.
- Las rutas de archivos se validan para impedir accesos fuera de la biblioteca.
- HTTPS se obtiene con un proxy inverso; ver la sección siguiente.

### Transmisión en línea y proxy inverso

- `public_url` define la dirección externa que usan listas M3U/PLS, códigos QR y webhooks. Sin ella se deduce de la petición.
- `trusted_proxies` lista las IP o CIDR de los proxies. Solo desde ellas se aceptan `X-Forwarded-For`, `X-Forwarded-Proto` y `X-Forwarded-Host`. La cadena se recorre de derecha a izquierda y se detiene en la primera IP no confiable, de modo que un cliente no puede falsificar su origen.
- Si llega una cabecera de proxy desde una IP no declarada, el panel lo avisa: es la causa habitual de que todos los oyentes parezcan tener la misma IP.
- Las transmisiones continuas envían `X-Accel-Buffering: no` y no se almacenan en caché. Los segmentos HLS sí pueden almacenarse, salvo cuando la estación tiene reglas de acceso, para que una caché no las evada.
- Límites configurables de oyentes por estación y por IP, para proteger el ancho de banda.
- Las cookies se marcan `Secure` cuando la conexión externa es HTTPS.
- Se incluyen ejemplos probados para Caddy y nginx, y notas para Traefik y Cloudflare.

## 8. API e integraciones

- API REST en `/api/v1`, descrita con OpenAPI. Dentro de `v1` solo habrá cambios compatibles.
- IDs permanentes para servidor, estaciones, playlists y pistas.
- WebSocket en `/api/v1/events`: envía el estado completo al conectar y luego cambios de pista, estado, oyentes, cola, peticiones y alertas.
- Anuncio mDNS `_rustycast._tcp.local.` con ID, versión y puerto. Se puede desactivar.

**Home Assistant.** La API permite iniciar, detener, saltar, cambiar de playlist, cambiar de preset DSP y ajustar la ganancia. La integración será un repositorio aparte en Python, compatible con HACS, posterior a v0.1.

**Webhooks.** Eventos: cambio de pista, estación caída o recuperada, petición recibida y alerta. Cada envío lleva firma HMAC-SHA256, límite de tiempo y reintentos con espera creciente. Se permiten destinos en la red local, porque son el uso principal, y por eso solo un administrador puede crearlos.

## 9. Interfaz web

Svelte 5 con TypeScript, Vite, Tailwind 4 y shadcn-svelte. El cliente de la API se genera desde OpenAPI. Las formas de onda usan wavesurfer.js y la reproducción HLS usa hls.js. El editor de EQ, los medidores y el calendario son propios.

- **Panel:** inicio, estación en vivo, biblioteca, playlists, calendario, DSP, peticiones, acceso, historial, usuarios y ajustes.
- **Páginas públicas:** reproductor y peticiones, en un paquete separado y mínimo.
- Español e inglés, modo claro y oscuro, uso desde el móvil y accesibilidad WCAG 2.1 AA.
- El historial de reproducción se exporta en CSV.

## 10. Instalación y operación

Datos en una carpeta: `rustycast.db`, `media/`, `cache/`, `backups/` y `config.toml`. Las variables de entorno tienen prioridad sobre el archivo.

- **Binarios** Linux x86-64 y ARM64, con checksums, generados por CI.
- **Docker** para ambas arquitecturas. Se recomienda red `host` en Linux, para ver la IP real del oyente y para mDNS.
- **Linux:** instalador con servicio systemd y usuario propio sin privilegios.
- **Proxmox:** un comando interactivo que pregunta LXC o VM, recursos, red y almacenamiento.
  - LXC, recomendado: Debian 13 sin privilegios, binario nativo y systemd, sin Docker.
  - VM: Debian 13 con imagen cloud e inicio por cloud-init.
- **Actualización** con un comando, que respalda antes la base de datos y vuelve atrás si el servicio no arranca.
- **Respaldos** diarios de la base de datos y la configuración, sin incluir la música.

El instalador vivirá en este repositorio. Proponerlo a community-scripts es un paso posterior, que requiere pruebas en un Proxmox real y revisión del autor.

## 11. Manejo de fallos

| Fallo | Respuesta |
|---|---|
| Archivo dañado o ausente | Saltar a la siguiente pista, marcarlo y avisar |
| Muchas pistas fallidas seguidas | Silencio, espera creciente y alerta, sin bucle de CPU |
| Error en el hilo de una estación | Reiniciar solo esa estación; las demás siguen |
| Base de datos ocupada o disco lleno | El audio sigue con la cola en memoria y se genera una alerta |
| Reinicio del proceso | Las estaciones activas vuelven a sonar; las playlists secuenciales conservan su posición |
| Webhook sin respuesta | Reintentos aislados, sin efecto en el audio |

## 12. Pruebas

- **DSP:** respuesta en frecuencia, true-peak por debajo del límite, ausencia de NaN y ausencia de clics al cambiar parámetros.
- **Sonoridad:** comparación con señales de referencia EBU.
- **Planificador:** pruebas de propiedades con reloj simulado: medianoche, cambio de hora, prioridades y anti-repetición.
- **Transmisión:** oyentes reales con ffmpeg como cliente, oyentes lentos y reconexión. HLS se prueba en Safari, Chrome y Firefox.
- **Acceso:** tabla de casos IPv4 e IPv6, proxies y cambios en caliente, ejecutada contra todas las vías.
- **Panel:** pruebas de extremo a extremo de los flujos principales.
- **Resistencia:** 24 horas continuas antes de publicar v0.1.
- **Hardware:** los objetivos de Raspberry Pi 4 y Proxmox solo se dan por cumplidos tras probarlos en equipos reales.

## 13. Licencias

RustyCast se publica con MIT. Dependencias con condiciones propias:

- **LAME** y sus bindings (LGPL): los binarios incluyen su aviso y las instrucciones para obtener el código y volver a enlazar.
- **Symphonia** (MPL-2.0): cualquier cambio a sus archivos se publica bajo MPL-2.0.

La CI revisa licencias con `cargo-deny` y cada versión incluye los avisos de terceros. La licencia del software no cubre los derechos de reproducción pública de la música, que corresponden a cada local.

## 14. Fases

Cada fase tiene su propio plan y termina con algo utilizable.

| Fase | Contenido | Termina cuando |
|---|---|---|
| 1. Motor | DSP, decodificación, crossfade, codificadores, HTTP, HLS y PCM | Una carpeta de música suena por todas las vías, incluida Snapcast |
| 2. Biblioteca | SQLite, escaneo, etiquetas, análisis, auto-cue y duplicados | Una biblioteca real queda analizada y se mezcla con cues automáticos |
| 3. Programación | Playlists, clockwheels, horarios, anti-repetición y peticiones | Una semana simulada cumple todas las reglas |
| 4. Acceso y API | Usuarios, IP, GeoIP, API, eventos, webhooks y mDNS | Todas las vías respetan las reglas y OpenAPI está completo |
| 5. Panel | Interfaz completa y páginas públicas | El criterio de éxito 1 se cumple desde el navegador |
| 6. Distribución | Binarios, Docker, Proxmox, documentación y mediciones | Instalación limpia probada y 24 horas sin cortes |

## 15. Diferencias entre este diseño y la versión 0.1

Cambios decididos durante la implementación. El resto del documento describe lo que hace el programa.

- **Umbrales de auto-cue fijos** (−40 LU y −8 LU), no ajustables por estación. En su lugar, cada pista admite puntos de cue manuales.
- **Rol adicional:** lector, que ve todo y no cambia nada.
- **Interfaz con componentes propios** en lugar de shadcn-svelte, y sin wavesurfer.js. Las formas de onda se dibujan con los datos que calcula el servidor.
- **Sin hls.js.** El reproductor usa HLS donde el navegador lo entiende por sí mismo y MP3 directo en los demás.
- **La programación es una línea de tiempo** de un día o una semana, con una fila por playlist, en lugar de un calendario semanal. Así ninguna tapa a otra cuando coinciden. La primera fila muestra lo que realmente suena.
- **Recuperar acceso:** el comando es `rustycast reset-access`.
- **`rustycast-store` depende** de los tipos de `dsp`, `engine` y `scheduler`, para guardar sus ajustes sin duplicar estructuras.
- **Proxmox 8** usa Debian 12 en el contenedor, porque su plantilla de Debian 13 requiere una versión más nueva.
- **Traefik y Cloudflare** están descritos, pero no probados.

Sin comprobar todavía: Raspberry Pi 4, servidor Proxmox real y 24 horas continuas.
