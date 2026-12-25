import { atom } from 'nanostores'

type Language = 'ru' | 'en'
const saved = localStorage.getItem('language')
export const language = atom<Language>(
  saved === 'ru' || saved === 'en' ? saved : /^ru\b/i.test(navigator.language) ? 'ru' : 'en'
)

language.subscribe((current) => {
  document.documentElement.lang = current
  document.title = 'Z-Torrent · ' + tr('Сервер', 'Server')
})

export function tr(ru: string, en: string): string {
  return language.get() === 'ru' ? ru : en
}

export function changeLanguage(next: Language): void {
  localStorage.setItem('language', next)
  language.set(next)
}
