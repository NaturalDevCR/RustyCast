# RustyCast

Radio autoalojada con varias estaciones para hoteles, bares, restaurantes y locales similares. Un solo programa pequeño, escrito en Rust, reproduce tu música todo el día, la mezcla, ajusta el sonido y la envía a cualquier reproductor de tu red o de internet.

[English](README.md)

![Una estación al aire](docs/images/station.webp)

## Qué hace

- **Auto-DJ.** Encuentra el inicio, el final y el punto de mezcla de cada canción y hace el crossfade. Listas por peso, por día y hora, cada cierta cantidad de canciones o minutos, o en un minuto fijo de la hora. Clockwheels, horario de cierre y reglas para no repetir canciones ni artistas.
- **Sonido.** Lleva todas las canciones a la misma sonoridad sin tocar los archivos. Después aplica ecualizador paramétrico de 10 bandas, ganancia automática, compresor de 4 bandas, ancho estéreo y limitador true-peak. Todo cambia mientras escuchas, y los preajustes pueden seguir un horario.
- **Transmisión.** MP3, Opus, FLAC y HLS en direcciones fijas, y audio sin comprimir para [Snapcast](docs/integrations.md#snapcast) y sus salas sincronizadas.
- **Peticiones.** Los clientes escanean un código QR, buscan en tu música y piden una canción. Tú decides los límites y si alguien debe aprobarlas.
- **Biblioteca.** Sube música desde el navegador o cópiala en la carpeta. Reproduce MP3, FLAC, WAV, AIFF, ALAC, AAC, Ogg Vorbis y Opus, y más formatos con FFmpeg. Edita etiquetas y portadas, y encuentra grabaciones repetidas aunque estén en formatos distintos.
- **Acceso.** Bloquea o permite direcciones IP y países enteros, limita los oyentes o acepta solo tu propia red. Funciona detrás de un [proxy inverso](docs/online.md).
- **Control.** Panel web en español e inglés para computadora y teléfono, cuatro roles, historial en CSV, webhooks y una [API REST](docs/integrations.md#api) documentada con eventos en vivo.

| | |
| --- | --- |
| ![Programación de un día](docs/images/schedule.webp) | ![Ecualizador](docs/images/sound.webp) |
| ![Biblioteca de música](docs/images/library.webp) | ![Resumen de todas las estaciones](docs/images/overview.webp) |

En la programación cada lista tiene su propia línea, sin importar cuántas coincidan. La primera línea muestra cuál suena.

## Instalación

### Proxmox VE

En la consola del servidor Proxmox. Pregunta si quieres un contenedor (LXC) o una máquina virtual:

```bash
bash -c "$(curl -fsSL https://raw.githubusercontent.com/NaturalDevCR/RustyCast/main/deploy/proxmox/rustycast.sh)"
```

### Linux

Debian 12, Ubuntu 24.04 o más nuevo, en x86-64 o ARM de 64 bits, por ejemplo una Raspberry Pi 4:

```bash
curl -fsSL https://raw.githubusercontent.com/NaturalDevCR/RustyCast/main/deploy/linux/install.sh | sudo sh
```

### Docker

```bash
docker run -d --name rustycast --network host --restart unless-stopped -v rustycast:/data -v ./music:/media/music ghcr.io/naturaldevcr/rustycast
```

También hay un [compose.yaml](compose.yaml). La imagen `latest-ffmpeg` reproduce además formatos poco comunes.

Después abre `http://<dirección>:8000`. La primera visita pide un código de configuración, que los instaladores muestran y Docker escribe en `docker logs rustycast`. La guía de [instalación](docs/installation.md) (en inglés) explica carpetas de música, actualizaciones, copias de seguridad y ajustes.

Para actualizar: `sudo rustycast-update` en Linux, `pct exec <ID> -- rustycast-update` en Proxmox. Antes guarda la base de datos, y si la versión nueva no arranca vuelve a la anterior.

## Ligero

Medido en un Apple M4 Pro con 4 estaciones, todos los efectos y 60 oyentes: 15 % de un núcleo y 52 MB de memoria. La imagen Docker descarga unos 41 MB. Todavía no se ha medido en una Raspberry Pi 4.

## Estado del proyecto

Es la primera versión. Cada parte tiene pruebas automáticas, y los instaladores se probaron en Debian 12 y 13 y Ubuntu 24.04. El de Proxmox se probó con comandos de Proxmox simulados y una máquina virtual Debian real, pero aún no en un servidor Proxmox real. Falta también una prueba de 24 horas seguidas. [Informa](https://github.com/NaturalDevCR/RustyCast/issues) lo que no funcione.

Previsto: transmisión en AAC e integración para Home Assistant.

## Más

[Instalación](docs/installation.md) · [En internet](docs/online.md) · [Integraciones y API](docs/integrations.md) · [Desarrollo](docs/development.md) (en inglés) · [Diseño](docs/superpowers/specs/2026-12-26-rustycast-v0.1-design.md)

## Licencia

[MIT](LICENSE). RustyCast contiene [obras de terceros](THIRD-PARTY.md) con sus propias licencias. Es un proyecto independiente, sin afiliación con AzuraCast.

La licencia cubre el programa, no la música. Reproducir música en público normalmente requiere una licencia de las sociedades de autores de tu país.
