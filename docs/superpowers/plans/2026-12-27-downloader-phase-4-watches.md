# Módulo de descargas, fase 4: plan de implementación

**Objetivo:** vigilar una playlist y que las canciones nuevas lleguen solas a la biblioteca y a la emisora.

**Arquitectura:** una vigilancia guarda el enlace, las opciones, el dueño y cada canción vista (`v5.sql`, `watches.rs` en `rustycast-store`). Un hilo que solo existe mientras hay algo que comprobar lee las listas (`downloads/watch.rs` en el servidor) y pone lo nuevo en la cola de la fase 2, que ya sabe saltar lo que está en la biblioteca y añadirlo a la playlist. El panel añade la pestaña **Vigiladas**.

**Especificación:** [2026-12-26-downloader-module-design.md](../specs/2026-12-26-downloader-module-design.md), secciones 7, 11, 12 y 13. Criterio de éxito 4.

## Restricciones globales

Las de la [fase 2](2026-12-27-downloader-phase-2-downloads.md).

## Decisiones

- Las canciones nuevas y su marca de "vista" se guardan en una sola transacción. Un corte no pierde ni repite ninguna.
- La carpeta se fija al crear la vigilancia, también si es una carpeta propia con el nombre de la lista. Si cambia el nombre de la lista, la carpeta no. Mover la carpeta en la biblioteca mueve también la vigilancia.
- El dueño es una cuenta. Las claves de API no pueden crear vigilancias, porque no hay a quién preguntar después por sus permisos.
- Los permisos del dueño se comprueban en cada comprobación, no solo al crearla. Si faltan, se pausa con el motivo.
- Los errores de red, de memoria o de bloqueo se reintentan en una hora. Los demás, en la siguiente comprobación.
- Las comprobaciones pendientes se miran cada hora con el mantenimiento general, así que pueden retrasarse hasta una hora.
- Al desinstalar el módulo, las canciones que esperaban en la cola dejan de contar como vistas, para que lleguen si se vuelve a instalar.

## Tareas

- [x] **1. Datos**: tablas, carpeta que se mueve, reglas de carpeta que se conservan. Pruebas del almacén.
- [x] **2. Comprobación y API**: `GET`/`POST /downloads/watches`, `PATCH`/`DELETE /downloads/watches/{id}`, `POST …/check`. Pruebas: canción nueva que llega sola a la emisora, lista vacía, permisos perdidos, hacerse cargo, incompleta, módulo desinstalado.
- [x] **3. Panel**: pestaña **Vigiladas** y formulario. Prueba de extremo a extremo.
- [x] **4. Documentación y prueba real.**

## Prueba real

Imagen `latest`, ARM64, 512 MB sin swap, 27 de diciembre de 2026. Se vigiló una lista pública de Deezer de 50 canciones con «solo las nuevas» y destino en una lista de la emisora. Para no depender de que alguien la cambiara, se borraron dos canciones de `watch_item` con el servidor parado y se adelantó la hora. Al minuto de arrancar, el servidor la miró solo: descargó una canción, reconoció la otra en la biblioteca y ambas quedaron en la lista de la emisora.

No se probó con una lista real de Spotify de más de 100 canciones.

## Revisión

Un segundo par de ojos encontró 12 defectos, todos corregidos y casi todos con prueba. Los principales: un manager podía dirigir una vigilancia de otros sitios de un administrador; comprobar permisos podía quitar una carpeta compartida a otras emisoras; las miradas bloqueaban las búsquedas de las personas; en listas incompletas, canciones antiguas contaban como nuevas; y si solo fallaba YouTube Music, la cola se detenía.
