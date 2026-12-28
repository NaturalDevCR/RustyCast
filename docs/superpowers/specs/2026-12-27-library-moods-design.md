# Ambientes de la biblioteca: especificación de diseño

- **Fecha:** 2026-12-27
- **Estado:** diseño aprobado el 2026-12-27
- **Alcance:** cada canción recibe sus ambientes (moods) sola. Se apoya en la [energía](2026-12-27-energy-design.md) y en las [listas dinámicas](2026-12-27-dynamic-playlists-design.md), que antes ganan una regla de energía

## 1. Objetivo

Alguien define una vez qué es "Fiesta" y RustyCast dice qué canciones lo son. Con eso filtra la biblioteca y llena listas. El selector de ambiente de cada estación y Home Assistant siguen como hoy, porque dependen de las listas.

### Criterios de éxito

1. Con un ambiente "Fiesta: energía de 7 a 10", toda canción analizada con esa energía lo muestra, y también las que lleguen después.
2. Una corrección a mano gana siempre, también después de analizar otra vez o de cambiar el ambiente, hasta que alguien vuelve a "automático".
3. Una lista con la regla "Ambiente es Fiesta" sigue sola a los cambios.
4. Antes de guardar un ambiente se ve cuántas canciones entran.

### Fuera de alcance

Detectar alegría o tristeza en el audio, modelos de IA, escribir ambientes en los archivos y leerlos de sus etiquetas.

## 2. Qué decide un ambiente

| Dato | Efecto |
|---|---|
| Energía desde y hasta | La canción debe estar en el rango, comparada como se ve |
| BPM desde y hasta, opcional | Igual. Una canción sin BPM no entra |
| Géneros que ayudan | Con uno de ellos, la canción entra aunque su energía quede hasta 2 puntos fuera del rango, o no se conozca |
| Géneros que nunca entran | Dejan fuera la canción |

- **El género ayuda y no manda.** Una canción sin género se decide por energía y tempo. El margen de 2 puntos cubre el error medio de la energía, que es de 1,3.
- **Solo géneros.** Sin rango de energía, los géneros que ayudan deciden solos.
- **Sin nada.** El ambiente se pone solo a mano. Sirve para "Romántica" o "Triste", que el audio no dice.
- **Palabras completas.** "House" incluye "Deep House", al contrario que en las reglas de listas. Aquí el género es una pista, y las etiquetas reales varían mucho. "Pop" no incluye "Popular".
- Una canción puede tener varios ambientes, o ninguno.

## 3. Datos

- Tabla `mood`: nombre y límites en JSON.
- Tabla `track_mood`: solo correcciones, con sí o no por canción y ambiente. Se borran con la canción o el ambiente.
- El resultado automático no se guarda. Se calcula al leer, como las reglas de las listas, y así nunca queda viejo.
- La regla `mood` de una lista guarda números y no nombres, para que un ambiente pueda cambiar de nombre. Un ambiente que usa una regla no se puede borrar, porque la lista cambiaría sin aviso.

## 4. API

| Ruta | Para qué | Quién |
|---|---|---|
| `GET /moods` | Ambientes, y con `count=true` sus canciones | Todos |
| `POST /moods`, `PUT` y `DELETE /moods/{id}` | Definirlos | Encargados de todas las estaciones |
| `POST /moods/preview` | Qué canciones entrarían | Los mismos |
| `PUT /moods/{id}/tracks` | Poner, quitar o volver a automático en varias canciones | Encargados, en sus canciones |

`Track` gana `moods`, `GET /tracks` el filtro `mood`, y las reglas de listas el tipo `mood`.

## 5. Panel

- **Biblioteca, botón Ambientes:** crear, cambiar y borrar, con vista previa. Si no hay ninguno, ofrece cuatro ejemplos en el idioma del panel: Calma, Suave, Animada y Fiesta. Nada se crea sin pedirlo.
- **Canciones:** sus ambientes salen junto al artista, y en los detalles se corrigen. Varias elegidas se corrigen juntas.
- **Filtros y reglas:** un campo Ambiente en cada uno.
- **Ajustes de una lista:** ofrece también los nombres de estos ambientes.

## 6. Pruebas

Límites y géneros sin base de datos; correcciones, filtro, regla, borrado y migración con ella; permisos por la API; el recorrido completo en el navegador.
