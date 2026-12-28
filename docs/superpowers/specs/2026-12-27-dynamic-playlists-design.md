# Listas dinámicas: especificación de diseño

- **Fecha:** 2026-12-27
- **Estado:** diseño aprobado el 2026-12-27; especificación aprobada el 2026-12-27
- **Versión:** 0.8.0, en una rama nueva desde `main`
- **Alcance:** fase 2 de 4 de [Tempo y tonalidad](2026-12-27-tempo-and-key-design.md). El AutoDJ armónico y la igualación de beats tendrán su propia especificación

## 1. Objetivo

Una lista se llena sola con las canciones que cumplen unas reglas: tempo, tonalidad, género, artista, año, carpeta y fecha de alta. Nadie tiene que mantenerla.

### Criterios de éxito

1. Una lista con "BPM de 120 a 126" y "tonalidad 8A y compatibles" suena solo con esas canciones.
2. Una canción nueva entra en la lista al terminar su análisis, sin que nadie haga nada. Si se corrige su BPM o su género, entra o sale enseguida.
3. "Agregadas en los últimos 30 días" sigue siendo cierto mañana, sin tocar nada.
4. Antes de guardar se ve cuántas canciones cumplen.
5. Con 20 000 canciones y 7 reglas, leer una lista tarda menos de 200 ms en el equipo de desarrollo.

### Fuera de alcance

Grupos de reglas unidos con "o", límites de cantidad, reglas por formato o calidad del audio, reglas por reproducciones, excluir una sola canción y cambios en cómo elige el AutoDJ.

## 2. Decisiones principales

| Decisión | Motivo |
|---|---|
| Las reglas son una sección más de cualquier lista, no otro tipo de lista | Horarios, peso, orden, ambientes, pedidos y compartir funcionan sin cambios |
| Las reglas suman canciones, igual que las carpetas | Se puede combinar con canciones elegidas a mano. Para limitar las reglas a una carpeta existe la regla de carpeta |
| Se evalúan al leer la lista, y no se guarda el resultado | Nunca queda desactualizado. Ya funciona así con las carpetas |
| Se evalúan en una función de Rust que SQLite llama por canción | Un solo lugar decide, se prueba sin base de datos y compara texto como el resto de RustyCast. Escribir SQL distinto por regla obligaría a repetirlo en cada consulta que usa listas |

## 3. Reglas

Una canción entra si cumple **todas** las reglas. Dentro de una regla basta **uno** de sus valores. Una lista sin reglas no recibe canciones por esta vía.

| Regla | Valores | Se cumple si |
|---|---|---|
| `tempo` | desde, hasta, o solo uno | El BPM que cuenta está en el rango, con los límites incluidos |
| `key` | tonalidades Camelot y "y compatibles" | La tonalidad que cuenta es una de ellas o, con la opción, compatible con una de ellas |
| `genre` | géneros, "es" o "no es" | Uno de los géneros de la canción es uno de ellos |
| `artist` | artistas, "es" o "no es" | El artista principal es uno de ellos |
| `year` | desde, hasta, o solo uno | El año está en el rango, con los límites incluidos |
| `folder` | carpetas, "dentro" o "fuera" | La canción está en una de ellas o en sus subcarpetas |
| `added` | últimos N días, o desde y hasta | Se agregó a la biblioteca en ese tiempo |

Detalles:

- **El valor que cuenta** de tempo y tonalidad es el manual, después el de la etiqueta y después el detectado. Los valores dudosos también cuentan, como en los filtros de la biblioteca.
- **Dato que falta.** Una canción sin BPM, tonalidad, género, artista o año no cumple una regla que lo pide. En cambio, sí cumple "no es": una canción sin género no es Navidad.
- **BPM enteros.** Se comparan como se ven: hasta 126 incluye 126,4, que el panel muestra como 126. Igual que los filtros de la biblioteca.
- **Texto.** No distingue mayúsculas, acentos ni signos. El valor tiene que ser completo: "House" no incluye "Deep House".
- **Varios géneros.** Una etiqueta como `House; Techno` se separa por `;`, `,` y `/`.
- **Artista principal.** Usa `artist_key`, igual que la anti-repetición: "Shakira feat. Rihanna" cuenta como Shakira. También cuenta el primero de una lista separada por `,` o `;`, como la que escriben las descargas.
- **Fechas.** "Últimos N días" son periodos de 24 horas hasta ahora. "Desde" y "hasta" son días completos en la zona horaria del servidor, porque la biblioteca es de todas las estaciones.
- **La misma regla puede repetirse**, por ejemplo "género es House" y "género no es Navidad".
- **Límites:** 20 reglas por lista, 50 valores por regla y 200 caracteres por valor.

### Lo que no cambia

- Una canción en la papelera, sin archivo o que no se puede reproducir no suena.
- Una estación nunca recibe canciones de carpetas que no puede usar.
- Una canción agregada también a mano conserva su posición y su peso. Las demás van al final, ordenadas por ruta, con peso 5, como las de carpetas.
- "Sin lista" en la biblioteca no muestra las canciones que entran por reglas.
- Los pedidos de los oyentes incluyen esas canciones si la lista los permite.

## 4. Datos

Migración `v9.sql`:

```sql
-- Songs that a playlist takes on its own, in JSON.
ALTER TABLE playlist ADD COLUMN rules TEXT NOT NULL DEFAULT '[]';
```

Módulo nuevo `rustycast-store/src/rules.rs`:

- `TrackRule`, el tipo de la sección 5. El servidor valida los límites antes de guardar.
- `matches(rules, song, now) -> bool`, sin acceso a la base de datos.
- `register(connection)`, que agrega `song_matches(...)` a SQLite. Se llama en todas las conexiones, al abrirlas. Las reglas ya leídas se guardan mientras dura la consulta, para no interpretar el JSON por cada canción.

Usa la opción `functions` de `rusqlite`, que ya es dependencia. No se agrega ninguna.

`members()` y `belongs()` en `folders.rs` son los dos lugares que deciden qué canciones tiene una lista. Ambos suman la condición nueva, y con eso la reciben el AutoDJ, los pedidos, los contadores y los filtros.

- **Carpeta renombrada.** `move_folder` cambia también las carpetas dentro de las reglas, en la misma transacción.
- **Lista compartida.** Usa las reglas de la original. Al independizarse recibe una copia, igual que con carpetas y canciones.
- **Reglas ilegibles**, por ejemplo si alguien edita la base de datos a mano: la lista se comporta como si ninguna canción las cumpliera, y queda en el registro. La estación sigue sonando.

## 5. API

`Playlist` tiene el campo nuevo `rules`.

```json
[
  { "type": "tempo", "min": 120, "max": 126 },
  { "type": "key", "keys": ["8A"], "compatible": true },
  { "type": "genre", "values": ["House", "Techno"], "not": false },
  { "type": "artist", "values": ["Shakira"], "not": true },
  { "type": "year", "min": 1990, "max": 1999 },
  { "type": "folder", "values": ["Fiesta"], "not": false },
  { "type": "added", "days": 30 },
  { "type": "added", "from": "2026-01-01", "to": "2026-06-30" }
]
```

| Ruta | Función | Rol |
|---|---|---|
| `PUT /stations/{station}/playlists/{playlist}/rules` | Guarda las reglas. Una lista vacía las quita | Manager |
| `POST /stations/{station}/playlists/{playlist}/rules/preview` | Dice cuántas canciones cumplen, cuánto duran y las 5 primeras, sin guardar | Manager |
| `GET /tracks/values?field=genre&search=` | Hasta 50 géneros o artistas de la biblioteca, con su número de canciones | El de la biblioteca |

- Responde `422` a un rango al revés, un valor fuera de límites, una tonalidad desconocida, una regla sin valores o una carpeta que la estación no puede usar.
- Responde `409` si la lista usa las canciones de otra.
- `GET /tracks/values` solo cuenta canciones de carpetas que la persona puede ver.
- La auditoría lo registra como `playlist.update`.

## 6. Panel

Sección **Reglas** en la página de la lista, debajo de **Carpetas**.

- **Agregar regla** abre un menú con los siete tipos. Cada regla es una fila con sus campos y un botón para quitarla.
- Género y artista sugieren valores de la biblioteca al escribir. Tonalidad y carpeta se eligen de una lista.
- Debajo se lee "34 canciones cumplen todas las reglas", con las primeras. Se actualiza al editar, con una pausa corta para no preguntar en cada tecla.
- Los cambios se aplican con **Guardar** o se dejan con **Descartar**, porque una regla a medias cambiaría lo que suena.
- Si ninguna canción cumple, un aviso lo dice. Se puede guardar igual: quizá las canciones llegan después.
- Si hay canciones sin analizar, dice cuántas, porque todavía pueden entrar.
- Una lista compartida muestra las reglas sin poder cambiarlas.
- En la página de listas, una etiqueta **Dinámica** marca las que tienen reglas.

Todo funciona con teclado, en móvil, y en inglés y español.

## 7. Actualización

Agregar, corregir, analizar, mover o borrar canciones ya hace que las estaciones lean otra vez sus listas. Las reglas lo aprovechan sin cambios.

El paso del tiempo no produce ese aviso. Cada hora, las estaciones con una regla de "últimos N días" leen sus listas otra vez. Una canción puede salir hasta una hora tarde.

Una lista que queda vacía se salta, como hoy una lista sin canciones.

## 8. Pruebas

- **Reglas, sin base de datos:** cada tipo con sus límites, datos que faltan, "no es", texto con acentos, varios géneros, artista con invitados, tonalidades compatibles y fechas.
- **Base de datos:** `members` y `belongs` coinciden; canción a mano y por regla aparece una vez; carpetas limitadas; compartir e independizar; carpeta renombrada; reglas ilegibles; migración desde una base de datos de 0.7.
- **Servidor:** permisos, errores `422` y `409`, vista previa igual al resultado guardado, y una corrección de BPM que cambia lo que la estación puede elegir.
- **Navegador:** crear una regla, ver el contador, guardar, recargar y quitarla; vista de solo lectura en una lista compartida; móvil.
- **Velocidad:** 20 000 canciones y 7 reglas, contra el criterio 5.

## 9. Entrega

Un PR hacia `main` con código, pruebas y documentación en `docs/library.md`, y después la versión 0.8.0. La base de datos cambia, así que las notas de la versión lo dicen.
