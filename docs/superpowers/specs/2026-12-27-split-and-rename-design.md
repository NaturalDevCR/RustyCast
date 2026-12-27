# Dividir grabaciones y renombrar: especificación de diseño

- **Fecha:** 2026-12-27
- **Estado:** diseño aprobado el 2026-12-27; especificación pendiente de revisión
- **Versión:** la siguiente a 0.5

## 1. Objetivo

Convertir una grabación larga (un álbum en un solo vídeo, una recopilación, un programa) en canciones sueltas, etiquetadas y numeradas. Funciona con lo que se descarga y con lo que ya está en la biblioteca. Además, dar nombre a los archivos con un formato, tanto en las partes como en las descargas y en la biblioteca.

### Criterios de éxito

1. Un vídeo de YouTube con capítulos se descarga como canciones sueltas, con título, artista, número y portada, sin escribir ningún tiempo.
2. Una grabación sin capítulos se divide por silencios. Cambiar un parámetro muestra los cortes nuevos en menos de un segundo, sin volver a leer el audio.
3. Nada dividido llega a la biblioteca sin revisión, salvo que alguien lo haya pedido y los cortes sean claros.
4. Reemplazar un archivo deja las partes en su sitio, en orden, en todas las playlists que lo usaban.
5. Varios archivos se renombran juntos, y antes se ve cómo queda cada uno.
6. Con todo apagado, las descargas dan los mismos archivos y nombres que hoy.

### Fuera de alcance

Archivos `.cue`, reconocer canciones por su sonido, separar canciones mezcladas sin pausa, fundidos en los cortes y sacar etiquetas del nombre de un archivo.

## 2. Decisiones principales

| Decisión | Motivo |
|---|---|
| Una **división** es un trabajo propio, con su tabla y su hilo | El mismo motor y la misma pantalla sirven para descargas y biblioteca |
| Una grabación descargada espera fuera de la biblioteca | Entera no debe sonar al aire, ni analizarse, ni aparecer en búsquedas |
| El volumen se mide una vez y se guarda como curva | Los parámetros se prueban al instante, y la misma curva dibuja la onda |
| Se corta y se convierte en un solo paso | Cada conversión con pérdida empeora el sonido |
| Los nombres se calculan solo en el servidor | La vista previa y el resultado no pueden diferir |

Se descartó importar la grabación y dividirla después en la biblioteca, porque podría emitirse entera y se convertiría dos veces. También `--split-chapters` de yt-dlp, porque solo entiende capítulos y no permite revisar.

## 3. Arquitectura

```text
descarga ────────┐
                 ├─ división ─ medir ─ detectar ─ revisar ─ cortar ─ importar
biblioteca ──────┘
```

| Lugar | Contenido |
|---|---|
| `rustycast-media`, `levels` | Medir la curva de volumen de un archivo |
| `rustycast-downloads`, `split` | Capítulos, listas de tiempos, silencios, intervalos. Funciones puras |
| `rustycast-downloads`, `naming` | Formatos de nombre. Función pura |
| `rustycast-downloads`, `convert` | Se amplía para cortar un tramo. Solo necesita FFmpeg y ffprobe, no yt-dlp |
| `rustycast-store` | `splits.rs` y migraciones |
| `rustycast-server`, `splits/` | Hilo, permisos, importación y reemplazo |
| `web` | Página de división, renombrado de varios archivos, opciones de descarga |

FFmpeg y ffprobe se toman del módulo de descargas si está listo; si no, del sistema. Sin ninguno, **Dividir** responde `409` con el código `ffmpeg_missing`, y el panel dice cómo conseguirlo. Dividir archivos de la biblioteca no exige el módulo.

El hilo existe solo mientras hay trabajo y hace una división a la vez. Usa los límites de memoria y tiempo que ya tienen los programas del módulo.

## 4. Detección

### Métodos

| Método | Origen |
|---|---|
| `chapters` | Capítulos que da yt-dlp, o los que lee ffprobe en el archivo |
| `tracklist` | Líneas con tiempo en la descripción, o una lista pegada a mano |
| `silence` | Curva de volumen |
| `interval` | Cada X segundos |
| `auto` | El primero de los tres primeros, en ese orden, que dé al menos dos partes. Nunca `interval` |

Un método que da menos de dos partes o más de 300 no sirve. En `auto` se prueba el siguiente; si se eligió a mano, la revisión lo explica.

### Lista de tiempos

- Acepta `m:ss`, `mm:ss` y `h:mm:ss`, al principio o al final de la línea, con o sin corchetes o paréntesis. Las líneas sin tiempo se ignoran.
- Los tiempos deben crecer y caer dentro de la grabación. Si no, la lista entera no vale. Una lista pegada indica la línea del problema.
- Si el primer tiempo pasa de 5 segundos, lo anterior queda como una parte sin nombre y sin seleccionar. Con 5 o menos, se une a la primera. Lo mismo vale para capítulos.

### Nombres

De cada nombre se quita la numeración inicial (`01.`, `1)`, `#3`), y el resto pasa por `song::split`, que ya separa `Artista - Título`. Sin artista, se usa el de la grabación. Sin nombre, el título es el de la grabación más el número de la parte.

### Silencios

La curva guarda un byte por cada 100 ms, con el volumen K de ese tramo. Cuatro horas ocupan unos 144 KB.

| Parámetro | Por defecto | Rango |
|---|---|---|
| Umbral, en LU respecto al volumen de la grabación | −35 | −60 a −15 |
| Duración mínima del silencio | 1,5 s | 0,3 a 10 s |
| Duración mínima de una canción | 60 s | 5 a 1800 s |

1. Se buscan los tramos por debajo del umbral con la duración mínima. Los del principio y el final no cortan.
2. Se recorren del más largo al más corto. Cada uno corta por su mitad si las dos partes que deja alcanzan la duración mínima de una canción.

El silencio que queda en los bordes no se recorta: el análisis de la biblioteca ya pone los puntos de entrada y salida.

### Cada X segundos

| Parámetro | Por defecto | Rango |
|---|---|---|
| Duración de cada parte | 10 min | 10 s a 2 h, en minutos y segundos |
| Buscar el punto más silencioso alrededor | apagado | ± 1 a 30 s, y nunca más de un cuarto de la duración |

Si el resto final dura menos de la mitad de una parte, se une a la anterior.

## 5. Una división

### Estados

```text
measuring → review → queued → cutting → done
```

También `failed` y `discarded`. Una división fallida se puede volver a intentar.

- **Un reinicio** devuelve `measuring` y `cutting` a su comienzo. Cada parte importada se anota con su pista, así que repetir no duplica nada.
- **Retención:** lo que espera revisión o falló se descarta a los 30 días, como la papelera. Descartar borra la grabación descargada, nunca un archivo de la biblioteca. La página dice cuándo ocurre.
- El registro de las terminadas se borra con los **Días de historial**.

### Revisión

La página `/splits/{id}` muestra:

- La onda con los cortes, que se mueven con ratón, dedo o teclado. Cada corte se puede escuchar desde 5 segundos antes.
- El método y sus parámetros. Cambiarlos recalcula las partes; si ya hay cambios a mano, pide confirmar que se pierden.
- La lista de partes: casilla, número, título, artista y duración. Se pueden partir, unir con la siguiente y quitar de la selección.
- **Intercambiar artista y título** en todas, para listas escritas al revés.
- Álbum, género y año comunes. El álbum es el de la grabación o, si no tiene, su título.
- Formato de audio, calidad, carpeta, playlist y formato de nombre, con el nombre final de cada parte.

Los cambios se guardan solos. Cada escritura lleva el número de versión que leyó; si otra persona cambió la división, responde `409` y la página recarga.

Una parte dura al menos 5 segundos. Las que ya están en la biblioteca, según la regla de las descargas, salen marcadas y sin seleccionar.

### Sin revisión

Con la revisión apagada, los cortes se aplican solos si el método da entre 2 y 300 partes. En `auto` con silencios, además, ninguna parte puede pasar de 20 minutos: indicaría que falta un corte. En cualquier otro caso, la división espera revisión y dice por qué. Las partes que ya están en la biblioteca no se cortan, pero sí se añaden a la playlist elegida.

## 6. Cortar e importar

1. Comprobar que la fuente existe y no cambió de tamaño ni de fecha desde que se midió. Si cambió, se mide otra vez y vuelve a revisión.
2. Comprobar el espacio libre, con la reserva de 500 MB de las descargas.
3. Cortar todas las partes seleccionadas en una carpeta temporal y comprobar la duración de cada una.
4. Solo si todas están bien, escribir etiquetas, número de pista y portada, e importarlas en orden.
5. Añadirlas a la playlist elegida o hacer el reemplazo.

Si falla el corte de una parte, no se importa ninguna.

**Original** copia el sonido sin convertir cuando es posible. El corte cae entonces en el paquete más cercano, a unos 20 ms. Una prueba con FFmpeg el 2026-12-27 dio dos reglas:

- Al copiar, `-ss` va después de la entrada. Antes de ella, Opus conserva 0,5 s de más.
- FLAC no se copia, se vuelve a codificar sin pérdida. Copiado, su cabecera declara la duración de la grabación entera.

Al convertir, `-ss` va antes de la entrada, para no decodificar la grabación desde el principio en cada parte.

### Desde la biblioteca

**Dividir** está en el menú de un archivo. Necesita permiso sobre él, como editar sus etiquetas. Por defecto, las partes van a la misma carpeta y el original no se toca.

Con **Reemplazar el original**:

- La carpeta es la del original, para que todas las emisoras que lo usaban puedan usar las partes.
- En cada playlist que lo contiene, las partes ocupan su lugar, en orden y con su mismo peso. El resto de la lista conserva su orden.
- El original va a la papelera. Todo el cambio en las playlists es una transacción. Restaurarlo lo devuelve a la biblioteca, pero no a las playlists.

### Desde una descarga

Las opciones de descarga ganan **Dividir grabaciones**, apagada por defecto:

| Opción | Por defecto |
|---|---|
| Método y sus parámetros | `auto` |
| Solo grabaciones de más de | 15 min |
| Revisar antes de guardar | sí |

- La búsqueda muestra cuántos capítulos o tiempos tiene una grabación, si el sitio ya lo dice.
- La descarga termina en `data/recordings/<división>/`, con el sonido original si RustyCast puede leerlo. La conversión se hace al cortar.
- La descarga pasa al estado nuevo `splitting` y sale de la cola, que sigue con otras. Termina en `done` con las partes, o en `cancelled` si se descarta. Cancelar una descarga en ese estado descarta su división.
- Una grabación de menos duración que el mínimo se guarda como hoy.
- Cada parte recuerda la fuente de la grabación, así que volver a descargarla la reconoce. Si se salta por eso y hay una playlist elegida, se añaden todas sus partes.
- Las vigilancias aceptan las mismas opciones. Lo que espere revisión no llega a la emisora hasta que alguien lo apruebe.
- Desinstalar el módulo conserva las divisiones pendientes, que necesitan entonces el FFmpeg del sistema.

Los respaldos contienen las divisiones, pero no las grabaciones. Al restaurar en otro equipo, una división sin su archivo falla con el motivo `source_gone`.

## 7. Nombres con formato

| Pieza | Valor |
|---|---|
| `{n}` | Número, con ceros según el mayor de la serie y al menos dos cifras |
| `{artist}`, `{title}`, `{album}`, `{year}` | Etiquetas |

- El formato tiene hasta 200 caracteres y contiene al menos `{n}` o `{title}`. Una pieza desconocida o una `/` es un error. El panel inserta las piezas con botones que llevan su nombre en el idioma de la persona.
- Una pieza vacía se lleva el texto que la sigue, o el anterior si es la última: sin artista, `{n} - {artist} - {title}` da `01 - Título`. Un paréntesis o corchete con todas sus piezas vacías se omite entero. Entre lo que queda a ambos lados siempre sigue un separador: `{title} ({year}) - {artist}` sin año da `Título - Artista`.
- El resultado pasa por `clean_name`. La extensión nunca cambia. Un nombre ocupado recibe ` (2)`; nada se sobrescribe.

| Dónde | Por defecto | Número |
|---|---|---|
| Partes | `{n} - {artist} - {title}` | Orden entre las seleccionadas |
| Descargas | `{artist} - {title}`, como hoy | Lugar en la selección |
| Vigilancias | `{artist} - {title}` | No se admite: el lugar en la lista cambia |
| Biblioteca | `{artist} - {title}` | Orden en que se ven |

Partes y biblioteca permiten elegir el primer número.

### Varios archivos de la biblioteca

**Renombrar** con más de un archivo seleccionado abre un diálogo con el formato y una tabla de nombre actual y nuevo. Solo cambia nombres de archivo, no etiquetas. Los que no se pueden cambiar aparecen con su motivo y no detienen a los demás. **Deshacer** devuelve los nombres anteriores en una sola petición; lo que cambió entretanto se queda como está y aparece con su motivo.

### Corregir antes de descargar

Cada resultado permite editar título y artista antes de descargar. Lo escrito manda sobre lo que diga el sitio y sobrevive a los reintentos. En Spotify y Deezer, la búsqueda en YouTube sigue usando los nombres del catálogo.

## 8. Permisos

| Acción | Quién |
|---|---|
| Dividir, revisar, descartar, renombrar | Managers y administradores, con las carpetas que puedan usar |
| Ver una división | Quien puede usar su carpeta: la del original, o la de la descarga |

La carpeta y la playlist se comprueban otra vez al aprobar. Una división sin revisión, al cortar. Cada aprobación, descarte y renombrado queda en el registro de actividad.

## 9. Datos

`download` gana la columna `names`: título y artista escritos a mano, en JSON. Las opciones de descarga ganan `name` y `split`, que faltan en lo guardado hasta ahora y toman su valor por defecto.

Tabla nueva `split`:

| Columna | Contenido |
|---|---|
| `id`, `version` | Identidad y número de versión |
| `state`, `error`, `message` | Estado y motivo |
| `track` | Archivo de la biblioteca, o nulo |
| `download` | Descarga de origen, o nulo |
| `recording` | Datos de la grabación en JSON: nombres, duración, tamaño, fecha, capítulos, descripción |
| `levels` | Curva de volumen |
| `method`, `parts`, `options` | JSON: método con parámetros, partes con su pista ya importada, destino |
| `folder` | Decide quién la ve |
| `created_by`, `created_at`, `expires_at`, `finished_at` | |

Mover o renombrar una carpeta en la biblioteca actualiza `folder` y `options`, como en las vigilancias.

El diseño de [tempo y tonalidad](2026-12-27-tempo-and-key-design.md) reserva `v6.sql`. Las migraciones de aquí toman el siguiente número libre en `main` al integrarse, y nunca se cambia una ya integrada. Ambos trabajos tocan además `library.rs` y la lista de la biblioteca, así que cada uno va en su propio worktree.

## 10. API

| Ruta | Función |
|---|---|
| `POST /tracks/names` | Renombrar varios. Con `dry_run`, solo la vista previa |
| `POST /tracks/names/undo` | Devolver los nombres de antes, también los que nadie podría escribir hoy, como `¿Quién?.mp3` con `?` |
| `POST /tracks/{track}/split` | Crear una división |
| `GET /splits` | Lista, sin curvas |
| `GET /splits/{id}` | Una, con partes y nombres finales |
| `PATCH /splits/{id}` | Cambiar partes, datos comunes u opciones |
| `POST /splits/{id}/detect` | Recalcular las partes con un método |
| `POST /splits/{id}/apply` | Aprobar y cortar |
| `POST /splits/{id}/retry` | Intentar otra vez |
| `DELETE /splits/{id}` | Descartar |
| `GET /splits/{id}/levels` | Curva de volumen |
| `GET /splits/{id}/audio` | La grabación, con rangos |

`POST /downloads` acepta `names` por canción. Un evento nuevo, `Splits`, avisa de los cambios.

## 11. Panel

- `/splits` lista las divisiones pendientes y terminadas. Se llega desde **Biblioteca** y desde **Descargas**, con un contador cuando algo espera revisión. No hay entrada nueva en el menú principal.
- La onda reutiliza lo que ya dibuja `web/src/ui/waves.ts`, si sirve para la curva.
- En pantallas estrechas, los cortes se editan también como tiempos en la lista.
- Todos los textos en inglés y español. Todo se puede hacer con teclado.

## 12. Pruebas

- **Puras:** capítulos, listas de tiempos reales y rotas, silencios sobre curvas sintéticas, intervalos, y formatos con piezas vacías y nombres peligrosos.
- **Con FFmpeg:** cada formato de origen con cada formato de destino. Se comprueban la duración, la suma de las partes y que el decodificador propio las lee.
- **Almacén:** reemplazo en playlists con orden y peso, migración con datos de la versión 0.5, carpetas movidas.
- **Servidor:** permisos, dos personas a la vez, reinicio a mitad de la importación, disco lleno, fuente cambiada o borrada, caducidad.
- **De extremo a extremo:** dividir un archivo de la biblioteca, descargar una grabación con capítulos y otra con silencios, renombrar varios y deshacer. Las fuentes falsas ganan esas grabaciones. Ninguna prueba pregunta a YouTube.
- **Real, a mano:** un vídeo con capítulos, otro con tiempos en la descripción y otro solo con silencios, en la imagen `latest` con 512 MB mientras suena una emisora.

## 13. Entregas

Una rama y un PR cada una. Cada una sirve por sí sola.

1. **Nombres:** `naming`, renombrar varios, formato en descargas y vigilancias, corregir antes de descargar.
2. **Dividir en la biblioteca:** curva, detección, corte, revisión y reemplazo.
3. **Dividir descargas:** capítulos y descripción de yt-dlp, grabaciones en espera, opciones y vigilancias.

## 14. Por comprobar

| Qué | Resultado |
|---|---|
| Ogg Vorbis copiado | Comprobado con FFmpeg en la entrega 2, en todas las combinaciones de formatos |
| Que el umbral de −35 LU y 1,5 s funcione | Comprobado el 2026-12-27 con grabaciones generadas: corta bien con fondo de CD, de vinilo (−55 dB) y de cinta (−65 dB). Con un vinilo gastado (−45 dB) hay que bajar el umbral a −25, y un directo sin pausas necesita una lista. Falta con grabaciones reales |
| Que yt-dlp dé capítulos y descripción al leer un solo vídeo con `--flat-playlist` | Falta con un vídeo real. Las pruebas usan un yt-dlp falso |
