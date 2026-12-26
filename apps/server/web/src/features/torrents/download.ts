import type { ApiRequest } from '../../api.js'

export async function download(
  request: ApiRequest,
  selected: string,
  setError: (message: string) => void,
  index: number,
  path: string
): Promise<void> {
  const name = path.split(/[\\/]/).pop() || 'download'
  try {
    const picker = (
      window as Window & {
        showSaveFilePicker?: (options: { suggestedName: string }) => Promise<FileSystemFileHandle>
      }
    ).showSaveFilePicker
    const handle = picker ? await picker.call(window, { suggestedName: name }) : null
    const response = await request('torrents/' + selected + '/files/' + index)
    if (handle && response.body) {
      await response.body.pipeTo(await handle.createWritable())
    } else {
      const link = document.createElement('a')
      link.href = URL.createObjectURL(await response.blob())
      link.download = name
      link.click()
      setTimeout(() => URL.revokeObjectURL(link.href), 60000)
    }
  } catch (e) {
    if (!(e instanceof DOMException && e.name === 'AbortError')) setError(String(e))
  }
}
