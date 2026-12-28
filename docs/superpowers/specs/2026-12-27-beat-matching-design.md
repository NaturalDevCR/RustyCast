# Igualar beats en la mezcla: especificación de diseño

- **Fecha:** 2026-12-27
- **Estado:** diseño aprobado el 2026-12-27
- **Versión:** 0.10.0, en una rama nueva desde `main`
- **Alcance:** fase 4 de 4 de [Tempo y tonalidad](2026-12-27-tempo-and-key-design.md)

## 1. Objetivo

La canción que entra suena a la velocidad de la que sale, con los golpes alineados. Después vuelve poco a poco a su velocidad original.

### Criterios de éxito

1. Con el ajuste apagado, una estación mezcla exactamente como hoy.
2. En una mezcla igualada, los golpes de las dos canciones quedan a 10 ms o menos, medido con audio sintético.
3. El tono de la canción no cambia.
4. Ante cualquier duda, la mezcla es el crossfade normal. Nunca hay un silencio ni una canción perdida por este ajuste.

### Fuera de alcance

Medir la energía de las canciones, mezclar graves aparte, cambiar la canción que ya suena, editar la posición de los beats y un ajuste distinto por lista.

## 2. Decisiones principales

| Decisión | Motivo |
|---|---|
| Un ajuste por estación, apagado al inicio, independiente de **Mezclar por tempo y tonalidad** | Sirve también para listas en orden fijo. Actualizar no cambia cómo suena una estación |
| Solo cambia la canción que entra | Un cambio de velocidad en la que suena se notaría |
| Cambiar la velocidad sin cambiar el tono | Un 6 % como en un vinilo es un semitono, y rompe la tonalidad compatible |
| WSOLA propio, sin dependencias | Con cambios de hasta 6 % copia casi todo el audio tal cual, y no difumina los golpes como un vocoder de fase |
| El motor decide con los datos de las dos canciones | Es quien sabe cuál suena de verdad |

## 3. Cuándo se iguala

Deben cumplirse todas:

- El ajuste está encendido y ninguna de las dos es una cuña.
- Las dos tienen beats fiables. Lo son con una confianza de tempo de `DOUBTFUL_BPM` o más, o si el BPM corregido o de la etiqueta coincide con ellos, contando doble y mitad. No lo son si ese BPM los contradice.
- Las dos tienen tonalidad, y es compatible.
- La que entra cambia su velocidad 6 % como máximo, contando doble y mitad.
- El crossfade dura al menos un compás de 4 golpes de la que sale.
- Durante la mezcla, cada golpe de la más lenta cae a 25 ms o menos de un golpe de la otra. Así se descartan las canciones con un tempo que cambia.
- La que sale ya volvió a su velocidad original.

Al saltar una canción a mano no se alinea nada. Si la siguiente ya estaba preparada, conserva su cambio de velocidad y vuelve a la original igual que siempre.

## 4. La mezcla

- **Duración `L`:** el crossfade, redondeado a golpes completos de la que sale.
- **Lugar:** con un punto de mezcla puesto a mano, la mezcla empieza ahí. Con el automático, *termina* ahí. El automático marca dónde la canción ya bajó 8 LU, o casi el final si termina de golpe; empezando ahí, los golpes de la que sale ya casi no se oirían.
- **Alineación:** el primer golpe de la que entra cae sobre un golpe de la que sale, el que deje el comienzo más cerca del lugar elegido. Si las dos tienen compases claros, se alinean primeros golpes de compás.
- **Volumen:** las dos se funden con potencia constante durante `L`.
- **Velocidad:** constante durante `L`, y después 20 segundos de vuelta a la original.
- **Precisión:** la mezcla empieza en la muestra exacta, no en el bloque de 20 ms.
- Si la siguiente canción no está lista a tiempo, crossfade normal.

## 5. Datos y API

- `rustycast-engine`: `Beats { grid, bars, key, mix_at }` en `TrackRequest`; `beat_match(salida, entrada, crossfade) -> Option<BeatMatch { start, secs, speed }>`, sin estado; `Stretch` cambia la velocidad en el hilo que decodifica; `Station::set_mixing(crossfade, beats)`.
- `rustycast-store`: `beats(track)` lee la rejilla y dice si es fiable. La base de datos no cambia.
- `StationSettings.beat_match: bool`.
- `UpcomingTrack.beat_match: bool`: se espera que entre igualada.

## 6. Panel

- **Ajustes > Reproducción:** interruptor **Igualar beats**, con la recomendación de un crossfade de 8 segundos o más.
- **A continuación:** una marca en las canciones que entrarán igualadas.

## 7. Pruebas

- **Velocidad:** duración, tono, golpes en su sitio, sin saltos, copia exacta después de volver a la velocidad original.
- **Decisión:** cada condición de la sección 3, doble y mitad, compases, punto puesto a mano y automático.
- **Mezclador:** golpes alineados a 10 ms en el audio que sale; el ajuste apagado da lo mismo que hoy; saltar, pausar y canción que llega tarde.
- **Base de datos y servidor:** fiabilidad, guardar el ajuste y marca en `queue`.
- **Navegador:** encender, guardar y recargar.
- **Música real:** el usuario escucha mezclas antes de publicar.

## 8. Plan de trabajo

1. `rustycast-engine`: `stretch.rs` y después `beats.rs`, con sus pruebas.
2. `deck.rs` y `mixer.rs`: velocidad, posición y comienzo exacto.
3. `rustycast-store` y `rustycast-server`: ajuste, datos y marca. Regenerar tipos.
4. Panel, textos y prueba de navegador.
5. Documentar en `docs/library.md` y `docs/sound.md`, medir CPU, todas las pruebas y PR. La versión solo con permiso del usuario.
