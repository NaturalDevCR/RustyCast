# Integrations and API

## Addresses

With `main` as the name of the station and `mp3` as the name of the output:

| Address | Use |
| --- | --- |
| `/listen/main/mp3` | The stream, for almost every player |
| `/listen/main.m3u`, `/listen/main.pls` | Playlist files for old players |
| `/hls/main/live.m3u8` | HLS, for phones that change networks. Some seconds later than the others |
| `/p/main` | Page with player and requests |

The panel shows them under "Addresses", together with the QR code.

## Snapcast

[Snapcast](https://github.com/badaix/snapcast) plays the same music at the same time in many rooms. It fetches raw audio from RustyCast:

1. In the station, under Listeners, enable raw audio for Snapcast. Choose a port and enter the address of the Snapcast server. The connection has no password, so only the addresses on this list are accepted.
2. Copy the line that the panel shows into the section `[stream]` of `/etc/snapserver.conf`:

   ```ini
   source = tcp://192.168.1.20:4953?name=Main&mode=client&sampleformat=48000:16:2&codec=flac
   ```

   If you use a program with a form instead, enter the address of RustyCast and the port as the host, such as `192.168.1.20:4953`, the mode `client` and the sample format `48000:16:2` for 16 bits or `48000:24:2` for 24 bits. Select FLAC for lossless transport.

3. Restart the Snapcast server.
4. Choose the new source for the group of every room, in the app or the web page of Snapcast. Rooms keep the source they had, and new ones start with the first one of `snapserver.conf`. In a fresh installation, that is an empty source called `default`.

The default is 16 bits. For 24 bits, mute the rooms, choose **24 bits** in **Listeners → Snapcast**, save, copy the updated line and restart Snapserver before unmuting. Mismatched formats can produce loud noise. RustyCast sends each 24-bit sample in the low bits of a signed little-endian 32-bit word, as expected by [Snapserver's FLAC encoder](https://github.com/snapcast/snapcast/blob/develop/server/encoder/flac_encoder.cpp). Changing the bit depth restarts the station. The [Hi-Fi preset](sound.md#hi-fi--transparent) leaves this connection setting unchanged.

The address has to be a number. Snapcast does not accept names here.

If nothing is heard:

- **The panel warns that Snapcast was refused.** Its address is not on the list. Add the one that the warning shows. If Snapcast runs on the same machine, that can be `127.0.0.1` or the address of the machine, depending on the line in `snapserver.conf`.
- **The station shows a listener with the output `pcm`.** The audio arrives at Snapcast. Check the source of the group, the volume and whether the room is muted.
- **Neither of them.** The mode of the source is not `client`, or its host is `0.0.0.0`: then Snapcast waits for audio instead of fetching it. Otherwise, Snapcast does not reach the port. Check the address and the port in `snapserver.conf` and the firewall. In Docker without the network of the host, the port has to be published too, such as `4953:4953`.

## API

Everything in the panel uses the same API, so other programs can do it too. The description in OpenAPI format is at `/api/v1/openapi.json`. Within `v1` there will only be compatible changes.

Create a key under Administration > API keys, with the smallest role that suffices and only for the stations it needs:

```bash
curl -H "Authorization: Bearer rc_…" http://192.168.1.20:8000/api/v1/stations
```

| | |
| --- | --- |
| `GET /api/v1/stations` | All stations with current track, state, volume and addresses |
| `POST /api/v1/stations/{id}/skip` | Next track |
| `POST /api/v1/stations/{id}/pause`, `…/resume` | Silence, and back |
| `PUT /api/v1/stations/{id}/volume` | `{"volume": 0.8}` |
| `PUT /api/v1/stations/{id}/manual` | `{"playlist": 3, "minutes": 60}` plays this playlist instead of the program |
| `DELETE /api/v1/stations/{id}/manual` | Returns to the program |
| `PUT /api/v1/stations/{id}/mood` | `{"mood": "Calm"}` leaves out the playlists of other moods, see below |
| `DELETE /api/v1/stations/{id}/mood` | Uses the playlists of all moods |
| `PUT /api/v1/stations/{id}/playlists/{playlist}/enabled` | `{"enabled": false}` turns a playlist off |
| `POST /api/v1/stations/{id}/dsp/preset` | `{"preset": "…"}` with an `id` from `GET /api/v1/presets` |
| `GET /api/v1/public/{name}` | Current track without a key, for your own website or a screen |

### Moods

A playlist can have one or more moods, which are set in its settings. A station offers all moods of its playlists. With a mood, it uses the playlists of that mood and those without any. Their hours, weights and switches stay as they are, so the mood continues when the next playlist of the day takes over.

These moods belong to playlists. Songs can have [moods of their own](library.md#moods), and the rule **Mood** fills a playlist with them.

- The change is heard from the next track on. Call `skip` afterwards to hear it at once.
- The queue, requests and a playlist started by hand play in any mood.
- If a mood leaves nothing to play, the station ignores it until there is something again.

All of these requests need the role `operator`.

### Live events

The WebSocket `/api/v1/events`, with the same key, first sends the complete state (`hello`), and then every change: `station`, `station_removed`, `queue`, `playlists`, `presets`, `requests`, `library`, `alerts`, `server`. Ignore types that you do not know. After `queue`, `playlists` or `presets`, load again what you need of them. With `?meters={id}` it also sends the levels of a station ten times per second.

### Home Assistant

The [integration for Home Assistant](https://github.com/NaturalDevCR/ha-rustycast) adds a media player for every station, with its moods, playlists and sound presets, sensors, and actions for automations. Any media player in Home Assistant can play the stations. It is installed with HACS and needs RustyCast 0.4.0 or later.

Home Assistant finds the server by itself, because RustyCast announces itself on the network as `_rustycast._tcp.local.`. Create an API key with the role `operator` for it.

## Webhooks

Under Administration > Webhooks, RustyCast calls an address of yours when something happens: `track_changed`, `station_state`, `request_received`, `wish_received` (a listener asks for a song that the station does not have) or `alert`.

```json
{
  "event": "track_changed",
  "at": 1798286584,
  "server": "ee6189e4…",
  "station": { "id": 1, "slug": "main", "name": "Main" },
  "data": {}
}
```

`data` depends on the event. The header `X-RustyCast-Signature` contains `sha256=` and the HMAC-SHA256 of the body with the secret of the webhook. Check it to be sure that the message comes from your server. `X-RustyCast-Delivery` stays the same when a message is sent again; after a failure there are three more attempts.
