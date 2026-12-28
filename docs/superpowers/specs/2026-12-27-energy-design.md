# Energía de las canciones: especificación de diseño

- **Fecha:** 2026-12-27
- **Estado:** diseño aprobado el 2026-12-27
- **Versión:** 0.10.0, junto con [Igualar beats](2026-12-27-beat-matching-design.md)

## 1. Objetivo

«Dancing Queen» y «Still Loving You» tienen un tempo parecido, pero no se sienten igual. El AutoDJ debe notarlo: compara cómo termina una canción con cómo empieza la otra.

### Criterios de éxito

1. Una balada con un comienzo suave no sigue a una canción de baile si hay otra opción que la anti-repetición permita.
2. Los beats no se igualan entre canciones de energía muy distinta.
3. Una biblioteca existente se completa sola en segundo plano. Mientras tanto, el AutoDJ se comporta como en la 0.9.0.
4. Un valor equivocado se corrige en el panel, y ningún análisis posterior pisa la corrección.

### Fuera de alcance

Reglas de listas y filtros de la biblioteca por energía, y planear la energía de una noche completa.

## 2. La medida

Un número de 1 a 10, como lo usan los DJ. Hay tres por canción: **toda la canción**, los **primeros 20 segundos** audibles y los **últimos 20** antes de que empiece a apagarse.

Sale de datos que el análisis de tempo ya calcula, con la canción llevada a su sonoridad media, porque la estación también iguala el volumen:

- **Nivel** del tramo frente al de toda la canción.
- **Ataques:** cuánto crece el espectro por segundo, que une fuerza y cantidad de golpes.
- **Brillo:** parte del sonido sobre 1500 Hz.
- **Graves:** golpes del bombo.

Los pesos salen de una medición con música real y etiquetada, y se documentan aquí. Sin ella son provisionales y no se publica.

## 3. Uso

- Dos canciones encajan en energía si el final de una y el comienzo de la otra difieren como máximo en 2,5 puntos. Si falta el dato de alguna, encajan, para que la ausencia no las aparte.
- **Mezclar por tempo y tonalidad:** se prefieren primero las que encajan en energía, y entre ellas valen los cuatro grupos de siempre. Un salto de energía se nota más que uno de tempo. Si ninguna encaja, los cuatro grupos entre todas.
- **Igualar beats** exige que encajen.
- Una corrección a mano cambia el valor de toda la canción, y mueve comienzo y final en la misma medida, sin salir de 1 a 10.

## 4. Datos y API

- `Rhythm.energy: Option<Energy { whole, start, end }>` y `RHYTHM_VERSION = 2`, que vuelve a pasar por la biblioteca. Las canciones conservan tempo y tonalidad mientras esperan.
- `v10.sql`: `energy`, `auto_energy`, `auto_energy_start` y `auto_energy_end` en `track`.
- `Track.energy: { value, manual, auto, start, end }`, con la corrección ya aplicada en `start` y `end`.
- `RhythmEdit.energy`, de 1 a 10. `UpcomingTrack.energy`. Orden `energy` en la biblioteca.
- `Mix.energy` en el planificador y `Beats.energy` en el motor, los dos con comienzo y final.

## 5. Panel

- **Biblioteca:** columna de energía, que ordena.
- **Detalles de la canción:** energía junto a tempo y tonalidad, con comienzo y final, y corrección a mano.
- **A continuación:** energía junto a BPM y tonalidad.

## 6. Pruebas

- **Medida:** batería rápida por encima de acordes largos; comienzo suave y final fuerte; el volumen del archivo no cambia el resultado; archivos cortos o en silencio sin valor.
- **Planificador:** energía antes que tempo, dato que falta, ninguna encaja, y las reglas de anti-repetición intactas.
- **Motor:** no iguala beats con energía distinta.
- **Base de datos:** migración, corrección, orden.
- **Servidor y navegador:** corregir, límites y ver los valores.
