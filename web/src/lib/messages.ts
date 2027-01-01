/**
 * Spanish versions of the explanations that the server sends in English. `{}` stands for a part
 * that changes. A test compares this list with the source code of the server.
 */
export const messages: Record<string, string> = {
  'Update the source migration helper and restart rustycast-sync.service':
    'Actualiza el servicio de migración del origen y reinicia rustycast-sync.service.',
  'Prepare a recurring copy first': 'Prepara primero una copia con sincronización automática.',
  'Prepare a verified copy first': 'Prepara primero una copia verificada.',
  'Unknown migration action': 'Actualiza el servicio de migración de este servidor.',
  'Linux migration helper unavailable': 'No está disponible el servicio de migración de Linux',
  'migration request too long': 'La solicitud de migración es demasiado larga',
  'migration helper did not reply': 'El servicio de migración no respondió',
  'confirm replacement first': 'Confirma primero el reemplazo de los datos',
  'recording changed during analysis': 'La grabación cambió durante el análisis',
  'interrupted or timed out': 'El proceso se interrumpió o agotó el tiempo de espera',
  'the external Python environment is managed outside RustyCast':
    'El entorno externo de Python se administra fuera de RustyCast',
  'unsupported deep analysis platform': 'Esta plataforma no admite el análisis profundo',
  'worker {}: {}': 'Proceso {}: {}',
  'excessive worker output': 'El proceso generó demasiados datos',
  'unexpected runtime release': 'Versión inesperada del entorno de ejecución',
  'missing FFmpeg': 'Falta FFmpeg',
  interrupted: 'Interrumpido',
  'unsafe runtime archive': 'El archivo del entorno de ejecución no es seguro',
  'invalid runtime path': 'La ruta del entorno de ejecución no es válida',
  'invalid section map': 'El mapa de secciones no es válido',
  // Names, files and folders
  'the name must have 1 to 60 characters': 'El nombre debe tener de 1 a 60 caracteres',
  'the description is too long': 'La descripción es demasiado larga',
  'the short name may only contain a-z, 0-9 and -':
    'El nombre corto solo puede contener a-z, 0-9 y -',
  '{} is already in use': '{} ya está en uso',
  '`{}` cannot be used as a name': '«{}» no se puede usar como nombre',
  'the path is too long': 'La ruta es demasiado larga',
  'the folder needs a name': 'La carpeta necesita un nombre',
  'this folder cannot be moved there': 'Esta carpeta no se puede mover ahí',
  'a folder with this name already exists': 'Ya existe una carpeta con este nombre',
  'a file with this name already exists': 'Ya existe un archivo con este nombre',
  'this folder cannot be deleted': 'Esta carpeta no se puede eliminar',
  'the folder contains other files': 'La carpeta contiene otros archivos',
  'the main folder is always shared': 'La carpeta principal siempre es compartida',
  'there is no such station': 'Esa estación no existe',
  'this station cannot use this folder': 'Esta estación no puede usar esta carpeta',
  'this station cannot use some of these tracks':
    'Esta estación no puede usar algunas de estas canciones',
  'a playlist can have up to 20 rules': 'Una lista puede tener hasta 20 reglas',
  'a rule needs a value': 'Falta un valor en una regla',
  'a rule can have up to 50 values': 'Una regla puede tener hasta 50 valores',
  'a value of a rule can have up to 200 characters':
    'Un valor de una regla puede tener hasta 200 caracteres',
  'a value of a rule is out of range': 'Un valor de una regla está fuera de rango',
  'a rule must not end before it begins': 'Una regla no puede terminar antes de empezar',
  'choose either the last days or two dates': 'Elige los últimos días o dos fechas, no ambos',
  'this playlist plays the tracks of another one':
    'Esta lista reproduce las canciones de otra lista',
  'the file name must keep its extension': 'El nombre del archivo debe conservar su extensión',
  'the format of names can have up to 200 characters':
    'El formato de los nombres puede tener hasta 200 caracteres',
  'the format of names cannot contain a slash':
    'El formato de los nombres no puede contener una barra',
  '`{}` cannot be a part of names': '«{}» no puede ser parte de los nombres',
  'the format of names needs the number or the title':
    'El formato de los nombres necesita el número o el título',
  'the first number can be up to 99999': 'El primer número puede ser hasta 99999',
  'there is nothing to name the file after': 'No hay nada con qué nombrar el archivo',
  'the file of `{}` no longer exists': 'El archivo de «{}» ya no existe',
  'the file is not available': 'El archivo no está disponible',
  'the file has changed since then': 'El archivo ha cambiado desde entonces',
  'files can have up to 4 GB': 'Los archivos pueden tener hasta 4 GB',
  'continue at {}': 'La subida debe continuar en el byte {}',
  'more data than announced': 'Llegaron más datos de los anunciados',

  // Tracks
  'this text cannot contain control characters':
    'Este texto no puede contener caracteres de control',
  'the CSV needs columns for track ID, artist, title and comment':
    'El CSV necesita columnas de ID de pista, artista, título y comentario',
  'the CSV could not be read: {}': 'No se pudo leer el CSV: {}',
  'the CSV contains no tracks': 'El CSV no contiene canciones',
  'invalid track ID': 'ID de pista no válido',
  'duplicate track ID in the CSV': 'ID de pista repetido en el CSV',
  'a comment is needed': 'Hace falta un comentario',
  'artist and title do not match (`{} — {}`)': 'El artista y el título no coinciden («{} — {}»)',
  'artist does not match (`{}`)': 'El artista no coincide («{}»)',
  'title does not match (`{}`)': 'El título no coincide («{}»)',
  'some rows did not pass validation': 'Algunas filas no superaron la validación',
  'the tags could not be written: {}': 'No se pudieron guardar las etiquetas: {}',
  'the cover could not be written: {}': 'No se pudo guardar la carátula: {}',
  'this image cannot be used: {}': 'Esta imagen no se puede usar: {}',
  'deep analysis needs a song between 30 seconds and 10 minutes':
    'El análisis profundo requiere una canción de entre 30 segundos y 10 minutos',
  'invalid deep analysis exclusions':
    'Revisa las rutas, los límites de duración y la cantidad de reglas de exclusión',
  'preview busy': 'Hay otras preescuchas en curso',
  'track excluded from deep analysis': 'Esta canción está excluida del análisis profundo',
  'invalid thread count or schedule': 'El número de hilos o el horario no es válido',
  'not enough memory or disk for deep analysis':
    'No hay suficiente memoria o espacio en disco para el análisis profundo',
  'select tracks, a folder or the entire library':
    'Selecciona canciones, una carpeta o toda la biblioteca',
  'Stem Fission Small is already installed': 'Stem Fission Small ya está instalado',
  'install Stem Fission Small first': 'Instala primero Stem Fission Small',
  'interrupted or excessive audio': 'La lectura se interrumpió o el audio es demasiado largo',
  'invalid stem file': 'El archivo de pistas separadas no es válido',
  'invalid stem offset': 'La posición de las pistas separadas no es válida',
  'invalid stem directory': 'La carpeta de pistas separadas no es válida',
  'deep analysis is already running': 'Ya hay un análisis profundo en curso',
  'deep analysis is not configured': 'El análisis profundo no está configurado',
  'use up to 64 marks within the song, at least 0.75 seconds apart':
    'Usa hasta 64 marcas dentro de la canción, separadas por al menos 0,75 segundos',
  'the track has not been analyzed yet': 'La canción todavía no se ha analizado',
  'the points must be in order: start, mix, end':
    'Los puntos deben estar en orden: inicio, mezcla, final',
  'the key must be a code from 1A to 12B': 'La tonalidad debe ser un código de 1A a 12B',
  'the tempo must be between 20 and 300': 'El tempo debe estar entre 20 y 300',
  'the name of a mood has 1 to 40 characters and no commas':
    'El nombre de un ambiente tiene de 1 a 40 caracteres y ninguna coma',
  'the library can have up to 50 moods': 'La biblioteca puede tener hasta 50 ambientes',
  'a rule of the playlist `{}` uses this mood': 'Una regla de la lista «{}» usa este ambiente',
  'there is no such mood': 'Este ambiente no existe',
  'the energy must be between 1 and 10': 'La energía debe estar entre 1 y 10',
  'the lowest tempo must not be above the highest':
    'El tempo mínimo no puede ser mayor que el máximo',
  'at most 100 tracks at once': 'Como máximo 100 canciones a la vez',
  'at most 10000 entries at once': 'Máximo 10000 entradas a la vez',
  'at most 10000 tracks at once': 'Como máximo 10000 canciones a la vez',
  'cannot access the file: {}': 'No se puede acceder al archivo: {}',
  'cannot read the tags: {}': 'No se pueden leer las etiquetas: {}',
  'cannot write the tags: {}': 'No se pueden escribir las etiquetas: {}',
  'the picture must be a JPEG, PNG or WebP image': 'La imagen debe ser JPEG, PNG o WebP',
  'cannot read the file: {}': 'No se puede leer el archivo: {}',
  'this format needs ffmpeg, which is not installed':
    'Este formato necesita ffmpeg, que no está instalado',
  'not a supported audio file: {}': 'No es un archivo de audio compatible: {}',
  'the file is damaged: {}': 'El archivo está dañado: {}',
  'the file contains no audio': 'El archivo no contiene audio',
  'analysis failed: {}': 'Falló el análisis: {}',
  cancelled: 'Cancelado',

  'skip at most 90 seconds': 'Se pueden omitir hasta 90 segundos',
  'choose 1 to 10 songs and 1 to 10000 votes':
    'Elige entre 1 y 10 canciones y entre 1 y 10000 votos',
  'too many energy curves': 'Demasiadas curvas de energía',
  'energy must be between 1 and 10': 'La energía debe estar entre 1 y 10',
  'choose an enabled music playlist of this station':
    'Elige una lista de música activa de esta estación',
  // Playlists, clockwheels and schedule
  'too many time windows': 'Demasiados horarios',
  'days go from 1 (Monday) to 7 (Sunday)': 'Los días van de 1 (lunes) a 7 (domingo)',
  'the last date is before the first date': 'La última fecha es anterior a la primera',
  'colors look like #1e90ff': 'Los colores se escriben como #1e90ff',
  'this repetition is out of range': 'Esta repetición está fuera del rango permitido',
  'the priority goes from -100 to 100': 'La prioridad va de -100 a 100',
  'the weight goes from 1 to 100': 'El peso va de 1 a 100',
  'the clockwheel `{}` uses this playlist': 'El clockwheel «{}» usa esta lista',
  'a clockwheel needs 1 to 60 steps': 'Un clockwheel necesita de 1 a 60 pasos',
  'a step plays 1 to 100 tracks': 'Un paso reproduce de 1 a 100 canciones',
  'a step uses a playlist that does not exist': 'Un paso usa una lista que no existe',
  'this playlist is off or empty': 'Esta lista está desactivada o vacía',
  'choose 1 minute to 7 days': 'Elige entre 1 minuto y 7 días',
  'this request has already been dealt with': 'Esta petición ya fue atendida',
  'a title is needed': 'Hace falta un título',
  'this text is too long': 'Este texto es demasiado largo',

  // Stations and sound
  'the station is off': 'La estación está apagada',
  'the station has reached its limit of listeners': 'La estación alcanzó su límite de oyentes',
  '`{}` is not a time zone': '«{}» no es una zona horaria',
  'a station needs 1 to 8 outputs': 'Una estación necesita de 1 a 8 salidas',
  'two outputs have the same name': 'Dos salidas tienen el mismo nombre',
  'this bit rate is not supported': 'Esta tasa de bits no es compatible',
  'the crossfade can last 0 to 12 seconds': 'El crossfade puede durar de 0 a 12 segundos',
  'the tempo may differ by 2 to 12 percent': 'El tempo puede variar entre un 2 y un 12 %',
  'the loudness must be between -30 and -8 LUFS': 'El volumen debe estar entre -30 y -8 LUFS',
  'anti-repetition covers one week at most':
    'La prevención de repeticiones cubre como máximo una semana',
  'too many entries in the sound schedule': 'Demasiadas entradas en el horario de sonido',
  'the sound schedule uses a preset that does not exist':
    'El horario de sonido usa un preajuste que no existe',
  'the limits for requests are too high': 'Los límites de peticiones son demasiado altos',
  'the volume goes from 0 to 1': 'El volumen va de 0 a 1',
  'built-in presets cannot be changed': 'Los preajustes incluidos no se pueden cambiar',
  'a playlist uses this preset': 'Una lista usa este preajuste',
  'there is no such sound preset': 'Ese preajuste de sonido no existe',
  'the sound schedule of a station uses this preset':
    'El horario de sonido de una estación usa este preajuste',
  '{} must be between {} and {}': '{} debe estar entre {} y {}',

  // Public page
  'the background needs a color': 'El fondo necesita un color',
  'the angle goes from 0 to 360 degrees': 'El ángulo va de 0 a 360 grados',
  'the picture can fade up to 100 % and blur up to 60 pixels':
    'La imagen se puede atenuar hasta 100 % y desenfocar hasta 60 píxeles',
  'each part of the page can appear only once':
    'Cada parte de la página puede aparecer solo una vez',
  'the text can have up to 5000 characters': 'El texto puede tener hasta 5000 caracteres',
  'the page can have up to 20 links': 'La página puede tener hasta 20 enlaces',
  'each link needs a name of up to 60 characters':
    'Cada enlace necesita un nombre de hasta 60 caracteres',
  'links begin with https://, http://, mailto: or tel:':
    'Los enlaces empiezan con https://, http://, mailto: o tel:',
  'CSS and JavaScript can have up to 200 KB each':
    'CSS y JavaScript pueden tener hasta 200 KB cada uno',

  // Access and network
  '`{}` is not an IP address or network': '«{}» no es una dirección IP ni una red',
  'this is not an IP address': 'Esto no es una dirección IP',
  '`{}` is not a two-letter country code': '«{}» no es un código de país de dos letras',
  'the list of allowed countries is empty': 'La lista de países permitidos está vacía',
  'this database does not contain countries': 'Esta base de datos no contiene países',
  'raw audio has no login, so it needs a list of allowed addresses':
    'El audio sin comprimir no tiene inicio de sesión, por lo que necesita una lista de direcciones permitidas',
  'the port for raw audio must be 1024 or higher':
    'El puerto para audio sin comprimir debe ser 1024 o mayor',
  'this port is already in use': 'Este puerto ya está en uso',
  'the token may only contain letters and digits': 'El token solo puede contener letras y números',

  // Moods
  'no playlist has this mood': 'Ninguna lista tiene este ambiente',
  'a playlist has up to 20 moods of up to 40 characters':
    'Una lista tiene hasta 20 ambientes de hasta 40 caracteres',

  // Administration
  'a trusted proxy cannot be the whole internet: anybody could forge an address':
    'Un proxy de confianza no puede ser todo Internet: cualquiera podría falsificar una dirección',
  'the public address must look like https://radio.example.com':
    'La dirección pública debe tener la forma https://radio.example.com',
  'history is kept for 7 to 3650 days, and at most 90 backups':
    'El historial se conserva de 7 a 3650 días, y como máximo 90 copias de seguridad',
  'API keys have no password': 'Las claves de API no tienen contraseña',
  'one of the stations does not exist': 'Una de las estaciones no existe',
  'this is not a URL': 'Esto no es una URL',
  'webhooks need an http or https address': 'Los webhooks necesitan una dirección http o https',
  'choose at least one event': 'Elige al menos un evento',
  'requests with a session need the header `{}`':
    'Las solicitudes con sesión necesitan el encabezado «{}»',
  '1 to 4 downloads at once, up to 300 seconds between them, and up to 2000 in an hour':
    'De 1 a 4 descargas a la vez, hasta 300 segundos entre ellas y hasta 2000 por hora',
  'the quality must be 128, 192, 256 or 320': 'La calidad debe ser 128, 192, 256 o 320',
  'API keys have to send all options': 'Las claves de API deben enviar todas las opciones',
  'choose at least one song': 'Elige al menos una canción',
  'a song needs a title': 'Una canción necesita un título',
  'only an account can watch playlists, not an API key':
    'Solo una cuenta puede vigilar listas, no una clave de API',
  'only playlists can be watched': 'Solo se pueden vigilar listas',
  'songs of a watched playlist have no number':
    'Las canciones de una lista vigilada no tienen número',
  'the interval must be 6, 12, 24 or 168 hours': 'El intervalo debe ser de 6, 12, 24 o 168 horas',
  'this playlist is paused': 'Esta lista está en pausa',
  'there is nothing to choose for this song': 'No hay nada que elegir para esta canción',
  // Splitting
  'only recordings of 10 seconds to 4 hours can be split':
    'Solo se pueden dividir grabaciones de 10 segundos a 4 horas',
  'this split cannot be changed right now': 'Esta división no se puede cambiar en este momento',
  'somebody else has changed this split, look at it again':
    'Alguien más cambió esta división, revísala otra vez',
  'splitting needs FFmpeg: install the download module, or FFmpeg on the server':
    'Dividir necesita FFmpeg: instala el módulo de descargas, o FFmpeg en el servidor',
  'this file is too short to be split': 'Este archivo es demasiado corto para dividirlo',
  'a number is outside of its limits': 'Un número está fuera de sus límites',
  'there can be up to 300 parts': 'Puede haber hasta 300 partes',
  'every part needs at least 5 seconds': 'Cada parte necesita al menos 5 segundos',
  'only a file of the library can be replaced':
    'Solo se puede reemplazar un archivo de la biblioteca',
  'this is not a year': 'Esto no es un año',
  'there is only one part, so there is nothing to split':
    'Solo hay una parte, así que no hay nada que dividir',
  'the songs are being saved already': 'Las canciones ya se están guardando',
  'fewer than two parts were found': 'Se encontraron menos de dos partes',
  'more than 300 parts were found': 'Se encontraron más de 300 partes',
  'line {} is not later than the one before': 'La línea {} no es posterior a la anterior',
  'the time in line {} is after the end of the recording':
    'El tiempo de la línea {} está después del final de la grabación',
  'the part of line {} is shorter than 5 seconds':
    'La parte de la línea {} dura menos de 5 segundos',
  'internal error, see the server log': 'Error interno, revisa el registro del servidor',
  'not found': 'No se encontró',
  'the disk is full': 'El disco está lleno',
}

const patterns = Object.entries(messages)
  .filter(([en]) => en.includes('{}'))
  .map(([en, es]) => {
    const parts = en.split('{}').map((p) => p.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'))
    return [new RegExp(`^${parts.join('(.+?)')}$`, 's'), es] as const
  })

/** The Spanish version of a message of the server, if there is one. */
export function spanish(message: string): string | undefined {
  if (Object.hasOwn(messages, message)) return messages[message]
  for (const [pattern, es] of patterns) {
    const values = pattern.exec(message)?.slice(1)
    if (values) return es.replace(/\{\}/g, () => values.shift() ?? '')
  }
  return undefined
}
