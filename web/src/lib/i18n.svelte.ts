import type { ApiError } from './api'
import { texts } from './texts'

export type Key = keyof typeof texts
type Code = 'en' | 'es'

class Lang {
  code = $state<Code>(
    (localStorage.getItem('lang') as Code | null) ??
      (navigator.language.toLowerCase().startsWith('es') ? 'es' : 'en'),
  )

  set(code: Code) {
    this.code = code
    localStorage.setItem('lang', code)
    document.documentElement.lang = code
  }
}

export const lang = new Lang()
document.documentElement.lang = lang.code

export function t(key: Key, params?: Record<string, string | number>): string {
  const text: string = texts[key][lang.code === 'es' ? 1 : 0]
  return params ? text.replace(/\{(\w+)\}/g, (_, name) => String(params[name] ?? '')) : text
}

/** For keys that are put together from values of the API. */
export function has(key: string): key is Key {
  return key in texts
}

export function errorText(e: ApiError): string {
  const key = `error.${e.code}`
  // Explanations of invalid input are only available in English, but better than nothing.
  return has(key) ? t(key) : e.message.charAt(0).toUpperCase() + e.message.slice(1)
}

/** Name of a preset: built-in ones are translated. */
export function presetName(name: string | null | undefined): string {
  if (!name) return t('sound.custom')
  const key = `preset.${name}`
  return has(key) ? t(key) : name
}
