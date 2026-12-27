# Moods e integración de Home Assistant: plan

Diseño: [2026-12-26-home-assistant-design.md](../specs/2026-12-26-home-assistant-design.md). Dos entregas, en este orden. Cada paso empieza por su prueba.

## A. RustyCast (este repositorio, un PR)

1. **Planificador** (`rustycast-scheduler`): `Playlist.moods`, `State.mood`. Con un mood activo se saltan las playlists de otros moods, y las ruedas cuyos pasos son todos de otros. Si no queda nada que sonar, se repite la elección sin mood. La cola, las peticiones y la playlist manual no se filtran. Pruebas en `tests/week.rs`.
2. **Almacén** (`rustycast-store`): `PlaylistSettings.moods` (JSON, sin migración), `Store::moods(station)` y `Store::set_playlist_enabled(id, enabled)`.
3. **Estación** (`live.rs`): `StationStatus.mood` y `.moods`, `Live::set_mood`. Un mood que ya no tiene ninguna playlist deja de estar activo. El mood se guarda con el estado del planificador.
4. **API** (`http/api`): `PUT` y `DELETE /stations/{id}/mood`, `PUT /stations/{id}/playlists/{playlist}/enabled`, los tres con rol `operator`.
5. **Eventos** (`app.rs`, `events.rs`): `playlists`, `presets`, `server`, y `name` en `hello`.
6. **Panel**: moods en el diálogo de la playlist, selector en la estación, textos en ambos idiomas. Prueba en `web/e2e/smoke.spec.ts`.
7. **Documentación**: `docs/integrations.md`, `web/openapi.json`, `web/src/lib/schema.d.ts`.

## B. Integración (`ha-rustycast`, repositorio propio)

| Archivo en `custom_components/rustycast` | Contenido |
|---|---|
| `api.py` | Cliente HTTP y WebSocket, sin nada de Home Assistant |
| `coordinator.py` | Estado completo, eventos, reconexión, clave rechazada |
| `config_flow.py` | Alta manual, mDNS, renovar la clave, cambiar la dirección |
| `entity.py` | Dispositivos, disponibilidad, alta y baja de entidades |
| `media_player.py`, `select.py`, `switch.py`, `sensor.py`, `binary_sensor.py` | Entidades |
| `media_source.py` | Estaciones en el explorador de medios |
| `services.py`, `repairs` en `issues.py` | Acciones y avisos |
| `diagnostics.py` | Diagnóstico sin claves ni direcciones |

Orden: cliente, coordinador y configuración; entidades; acciones, avisos y fuente de medios; README y CI. Después, prueba con un RustyCast real y un contenedor nuevo de Home Assistant.
