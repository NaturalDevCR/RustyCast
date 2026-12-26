# Fase 1: motor de audio. Plan de implementación

> **Para agentes:** ejecutar tarea por tarea con `superpowers:executing-plans`. Los pasos usan casillas para el seguimiento.

**Objetivo:** una carpeta de música suena sin cortes por MP3, Opus, FLAC, HLS y PCM para Snapcast, con DSP ajustable en vivo.

**Arquitectura:** cada estación tiene un hilo de audio que mezcla, procesa y codifica bloques de 20 ms al ritmo de un reloj monotónico. Un hilo aparte decodifica cada pista por adelantado. Los paquetes codificados pasan a *hubs* en memoria, de donde los leen HTTP, HLS y TCP en Tokio.

**Stack:** Rust 2024, symphonia 0.6, symphonia-adapter-libopus 0.3, rubato 5, mp3lame-encoder 0.3, opus 0.4, flacenc 0.5, ogg 0.9, ebur128 0.1, axum 0.8, tokio 1.

Este plan fija interfaces, algoritmos y pruebas. El código completo queda en los commits de cada tarea y no se duplica aquí.

## Restricciones globales

- Formato interno: 48 kHz, estéreo entrelazado, `f32`. Bloque: 960 frames (20 ms).
- `rustycast-dsp` no hace E/S y no asigna memoria al procesar.
- El hilo de audio no espera a la red ni al disco.
- Cada combinación de formato y bitrate se codifica una sola vez.
- Limitador a −1 dBTP de fábrica, activo aun con bypass.
- Puerto PCM apagado de fábrica; exige lista de IP permitidas.
- Hasta la fase 4 no hay usuarios: los controles solo responden a peticiones desde el propio equipo.
- No se copia código de AzuraCast.

## Archivos

| Archivo | Responsabilidad |
|---|---|
| `crates/rustycast-dsp/src/biquad.rs` | Filtro biquad con rampa de coeficientes |
| `crates/rustycast-dsp/src/settings.rs` | Parámetros, validación y presets |
| `crates/rustycast-dsp/src/{eq,agc,multiband,stereo,limiter}.rs` | Una etapa por archivo |
| `crates/rustycast-dsp/src/chain.rs` | Orden de etapas, bypass y medidores |
| `crates/rustycast-media/src/{decode,resample,ffmpeg}.rs` | Archivo a PCM interno |
| `crates/rustycast-engine/src/deck.rs` | Decodificación anticipada en un hilo |
| `crates/rustycast-engine/src/mixer.rs` | Crossfade entre dos decks |
| `crates/rustycast-engine/src/encode/{mp3,opus,flac}.rs` | Codificadores |
| `crates/rustycast-engine/src/{hub,hls}.rs` | Distribución y segmentos |
| `crates/rustycast-engine/src/{source,station}.rs` | Origen de pistas y ciclo de la estación |
| `crates/rustycast-server/src/{main,config,http,listen,pcm}.rs` | Binario, configuración y red |

## Tarea 1: DSP

**Produce:**

```rust
pub const SAMPLE_RATE: f32 = 48_000.0;
pub struct DspSettings { /* Copy, serde */ }
impl DspSettings {
    pub fn preset(p: Preset) -> Self;
    pub fn validate(&self) -> Result<(), InvalidSetting>;
}
pub struct Chain;
impl Chain {
    pub fn new(settings: DspSettings) -> Self;
    pub fn apply(&mut self, settings: DspSettings);
    pub fn process(&mut self, interleaved: &mut [f32]);
    pub fn meters(&self) -> Meters;
}
```

**Algoritmos:**

- Los biquads interpolan coeficientes durante 1024 muestras. La región de estabilidad es convexa, así que cada punto intermedio es estable.
- Multibanda: cruces Linkwitz-Riley de 4.º orden con compensación de fase, para que la suma sea plana sin compresión.
- Limitador: detección con sobremuestreo ×4, mínimo deslizante sobre la ventana de anticipación y promedio de esa ventana. La ganancia ya llegó al valor necesario cuando sale el pico.

- [ ] Pruebas: respuesta de EQ a ±0,2 dB; suma multibanda plana a ±0,2 dB; true-peak ≤ −1 dBTP con ruido, senos y transitorios, medido con `ebur128`; AGC converge al objetivo y no sube el ruido de fondo; sin NaN ante entradas NaN o infinitas; sin saltos al cambiar parámetros.
- [ ] Verlas fallar, implementar, verlas pasar: `cargo test -p rustycast-dsp`
- [ ] Commit

## Tarea 2: Decodificación

**Produce:**

```rust
pub struct Decoder;
impl Decoder {
    pub fn open(path: &Path) -> Result<Self, DecodeError>;
    pub fn tags(&self) -> &Tags;               // title, artist, album
    pub fn read(&mut self, out: &mut Vec<f32>) -> Result<bool, DecodeError>; // false al terminar
    pub fn abort_handle(&self) -> AbortHandle;
}
```

- [ ] Pruebas con tonos generados: WAV 44,1 kHz a 48 kHz conserva duración (±1 ms), frecuencia y nivel; mono pasa a estéreo; archivo dañado devuelve error sin pánico. Con ffmpeg disponible: MP3, FLAC, AIFF, ALAC, Vorbis, Opus, AAC y WMA.
- [ ] Implementar y verificar: `cargo test -p rustycast-media`
- [ ] Commit

## Tarea 3: Deck y mezcla

**Produce:**

```rust
pub struct TrackRequest {
    pub path: PathBuf, pub title: Option<String>, pub artist: Option<String>,
    pub gain_db: f32, pub cue_in: f64, pub cue_out: Option<f64>, pub mix_at: Option<f64>,
}
pub trait TrackSource: Send {
    fn next_track(&mut self) -> Option<TrackRequest>;
    fn track_failed(&mut self, track: &TrackRequest, reason: &str);
}
pub struct Mixer;  // render(&mut self, out: &mut [f32]) -> Option<MixerEvent>
```

El deck adelanta 15 s. La mezcla empieza cuando la pista terminó de decodificarse y queda en memoria justo la duración del crossfade; así no depende de la duración declarada en el archivo. `cue_out` y `mix_at` tienen prioridad.

- [ ] Pruebas: crossfade de potencia constante sin huecos; pista más corta que el crossfade; archivo dañado se salta; varias fallas seguidas aplican espera creciente y dan silencio; `skip` funde sin clic.
- [ ] Implementar, verificar y commit

## Tarea 4: Codificadores, hubs y HLS

**Produce:**

```rust
pub struct Packet { pub data: Bytes, pub frames: u32 }
pub trait Encoder: Send { fn encode(&mut self, pcm: &[f32], out: &mut Vec<Packet>) -> Result<(), EncodeError>; }
pub struct Hub;    // publish(Packet), subscribe() -> (Vec<Packet>, Receiver)
pub struct HlsSegmenter; // push(&Packet), playlist() -> String, segment(u64) -> Option<Bytes>
```

- MP3: cada `Packet` es exactamente un frame, para entrar en cualquier punto y cortar segmentos.
- HLS: segmentos de unos 4 s con etiqueta ID3 `PRIV` de marca de tiempo; ventana de 6. Todos los bitrates cortan en el mismo punto.
- Opus: cada oyente recibe su propio flujo Ogg, con posición desde cero.
- Un oyente lento salta paquetes completos.

- [ ] Pruebas: cada formato se decodifica de vuelta con el tono correcto; límites de frame MP3; marca de tiempo y secuencia HLS; oyente lento no frena a otro.
- [ ] Implementar, verificar y commit

## Tarea 5: Estación y servidor

Rutas: `/listen/{estacion}/{salida}`, `/listen/{estacion}.m3u`, `/listen/{estacion}.pls`, `/hls/{estacion}/live.m3u8`, `/hls/{estacion}/{salida}/index.m3u8`, `/hls/{estacion}/{salida}/{n}.mp3`, `GET /api/v1/stations`; y solo desde el propio equipo, `GET|PUT /api/v1/stations/{id}/dsp`, `POST /api/v1/stations/{id}/skip`. En `/` hay una página de prueba provisional.

- El hilo de estación se reinicia solo tras un pánico, sin afectar a las demás.
- Los controles comprueban IP de origen, `Host` y `Origin`, para que una web externa abierta en el mismo equipo no pueda usarlos.

- [ ] Pruebas: metadatos ICY en su posición; listas; controles rechazados desde otra IP, otro `Host` u otro `Origin`; PCM rechaza IP fuera de la lista; configuración inválida da un mensaje claro.
- [ ] Implementar, verificar y commit

## Tarea 6: Verificación real

- [ ] ffmpeg graba 60 s de cada vía: sin errores de decodificación, sin silencios inesperados y true-peak dentro del límite.
- [ ] HLS en AVPlayer (motor de Apple) y en Chromium.
- [ ] Snapserver real en Docker recibe el flujo PCM.
- [ ] Cambio de preset en vivo, visible en la señal y sin cortes.
- [ ] CPU y memoria con 4 estaciones, anotando el equipo usado.
- [ ] CI en x86-64 y ARM64: `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test`.
- [ ] README con instrucciones de prueba y pull request.
