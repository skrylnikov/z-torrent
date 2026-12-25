const saved = localStorage.getItem('language')
export const language =
  saved === 'ru' || saved === 'en' ? saved : /^ru\b/i.test(navigator.language) ? 'ru' : 'en'
document.documentElement.lang = language
document.title = 'Z-Torrent · ' + tr('Сервер', 'Server')

export function tr(ru: string, en: string): string {
  return language === 'ru' ? ru : en
}

export function changeLanguage(): void {
  localStorage.setItem('language', tr('en', 'ru'))
  location.reload()
}
