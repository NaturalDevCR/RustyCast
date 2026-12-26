import type { ApiError } from './api'
import { spanish } from './messages'
import { texts } from './texts'

export type Key = keyof typeof texts
/** The languages of the interface, each with its own name. */
export const LANGUAGES = { en: 'English', es: 'Español' }
export type Code = keyof typeof LANGUAGES

const stored = localStorage.getItem('lang')

class Lang {
  code = $state<Code>(
    stored === 'en' || stored === 'es'
      ? stored
      : navigator.language.toLowerCase().startsWith('es')
        ? 'es'
        : 'en',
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
  return has(key) ? t(key) : serverText(e.message)
}

/** An explanation of the server, which writes them in English. */
export function serverText(message: string): string {
  const text = lang.code === 'es' ? (spanish(message) ?? t('refused', { message })) : message
  return text.charAt(0).toUpperCase() + text.slice(1)
}

/** Name of a preset: built-in ones are translated. */
export function presetName(name: string | null | undefined): string {
  if (!name) return t('sound.custom')
  const key = `preset.${name}`
  return has(key) ? t(key) : name
}
