# AutoDJ armónico: especificación de diseño

- **Fecha:** 2026-12-27
- **Estado:** diseño aprobado el 2026-12-27
- **Versión:** 0.9.0, en una rama nueva desde `main`
- **Alcance:** fase 3 de 4 de [Tempo y tonalidad](2026-12-27-tempo-and-key-design.md). Igualar beats tendrá su propia especificación

## 1. Objetivo

La siguiente canción se parece a la que suena: tempo cercano y tonalidad compatible, si hay alguna que además cumpla todo lo demás.

### Criterios de éxito

1. Con el ajuste apagado, una estación elige exactamente las mismas canciones que hoy.
2. Con el ajuste encendido, la anti-repetición, los horarios, los pesos de las listas y los ambientes se cumplen igual que hoy.
3. Con música analizada y variada, la mayoría de los cambios tiene tempo cercano, y muchos más que sin el ajuste tienen también tonalidad compatible.
4. Una canción sin BPM ni tonalidad sigue sonando.

### Fuera de alcance

Cambiar la velocidad, alinear golpes, elegir la lista según el tempo, y un ajuste distinto por lista.

## 2. Decisiones principales

| Decisión | Motivo |
|---|---|
| Un ajuste por estación, apagado al inicio | La mezcla ocurre entre canciones de listas distintas. Actualizar no cambia cómo suena una estación |
| Primero se elige la lista y después la canción | Los pesos entre listas siguen siendo exactos |
| Solo ordena lo que la anti-repetición ya permite | Una mezcla mejor nunca justifica repetir |
| Azar dentro del mejor grupo, no la canción más parecida | Elegir siempre la mejor produce la misma secuencia una y otra vez |
| Tempo antes que tonalidad | Un salto de tempo se nota más que uno de tonalidad, y la tonalidad detectada falla más |

## 3. Elección

La comparación es con la última canción que se eligió, sin contar cuñas. Vale también si llegó por la cola o por un pedido, y se conserva al reiniciar.

De las canciones que la lista puede poner, se usa el primer grupo que tenga alguna:

1. Tempo cercano y tonalidad compatible.
2. Tempo cercano.
3. Tonalidad compatible.
4. Todas.

Dentro del grupo decide lo de siempre: azar en **Aleatorio** y peso en **Al azar según peso**.

- **Tempo cercano:** el mayor supera al menor hasta en el porcentaje elegido, 6 % al inicio y de 2 a 12 %. También si uno es el doble del otro: 70 y 140 van juntos.
- **Tonalidad compatible:** la misma, un número al lado con la misma letra, o el mismo número con la otra letra. Es la regla de `MusicalKey::compatible`, y una prueba comprueba que coincidan.
- **Sin dato,** no es cercano ni compatible.
- **Aleatorio** pone cada canción una vez por ronda. Al final de la ronda quedan menos opciones y puede haber saltos.
- No cambia **En el orden de la lista**, ni las cuñas, ni la cola, ni los pedidos.

## 4. Datos y API

- `rustycast-scheduler`: `Mix { bpm, key }` en `Candidate` y `TrackFacts`; `Rules.harmonic` con la tolerancia o nada; `State` recuerda el `Mix` de la última canción. Un estado guardado por una versión anterior sigue siendo válido.
- `StationSettings.harmonic: { enabled: bool, tempo_percent: number }`. Fuera de 2 a 12 responde `422`.
- `UpcomingTrack` tiene `bpm` y `key`.
- La base de datos no cambia.

## 5. Panel

- **Ajustes > Reproducción:** interruptor **Mezclar por tempo y tonalidad** y, si está encendido, la diferencia máxima de tempo.
- **A continuación:** BPM y tonalidad junto a cada canción que los tenga.
- La previsión ya usa la misma decisión que la emisión, así que muestra la mezcla real.

## 6. Pruebas

- **Planificador:** apagado da la misma semana que hoy; orden de los cuatro grupos; doble y mitad; datos que faltan; anti-repetición y rondas intactas; pesos; continuidad tras un pedido, una cuña y un reinicio; previsión igual a la realidad.
- **Base de datos:** el valor manual manda; regla de tonalidad igual a `MusicalKey`.
- **Servidor:** guardar, límites y datos en `queue`.
- **Navegador:** encender, guardar y recargar.

## 7. Plan de trabajo

1. `rustycast-scheduler`: pruebas en `tests/week.rs`, después `Mix` y el filtro en `draw`.
2. `rustycast-store`: leer tempo y tonalidad en `candidates` y `FACTS`, y el ajuste en `model.rs`.
3. `rustycast-server`: validar, pasar a `Rules`, `UpcomingTrack`, y regenerar tipos.
4. Panel, textos y prueba de navegador.
5. Documentar en `docs/library.md`, todas las pruebas y PR. La versión solo con permiso del usuario.
