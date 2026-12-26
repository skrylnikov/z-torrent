import { language, tr } from './language.js'

export type ApiRequest = (path: string, body?: BodyInit, signal?: AbortSignal) => Promise<Response>

export function createRequest(key: string, logout: () => void): ApiRequest {
  return async function request(
    path: string,
    body?: BodyInit,
    signal?: AbortSignal
  ): Promise<Response> {
    const res = await fetch('/api/' + path, {
      method: body === undefined ? 'GET' : 'POST',
      headers: {
        'Accept-Language': language.get(),
        Authorization: 'Bearer ' + key,
        ...((path === 'settings' || path === 'media/duration') && body
          ? { 'Content-Type': 'application/json' }
          : {}),
      },
      ...(body !== undefined ? { body } : {}),
      ...(signal ? { signal } : {}),
    })
    if (res.status === 401) {
      logout()
      throw Error(tr('Неверный пароль', 'Incorrect password'))
    }
    if (!res.ok) throw Error((await res.text()) || tr('Ошибка сервера', 'Server error'))
    return res
  }
}
